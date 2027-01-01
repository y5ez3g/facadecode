# Qwen Code

This page describes how Facade Framework starts Qwen Code, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/qwen/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Qwen Code 0.35.0 on macOS and 0.35.1 on both macOS
and Windows.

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

The [README](README.md) explains the rest of this design. Here, an unattended start means a start in the background
or by another agent, as shown in the third row.

## Start

Facade Framework starts `qwen` or the program named in your entry. If you choose a model, Facade Framework passes it
with `--model`. Facade Framework passes no effort, and choosing one is an error. Set it in Qwen Code's own settings.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. Qwen Code asks for approvals as you set it up, keeps its sandbox, and updates itself. |
| YOLO on, started in front of you | `--yolo` and `QWEN_SANDBOX=false`. Questions at the start and updates stay as you left them. |
| YOLO on, in the background or by an agent | The same, plus the settings below for automatic updates and questions at the start. |

- **Sandbox.** `QWEN_SANDBOX=false` overrides `--sandbox` and the sandbox setting in your configuration. On Linux, the
  tool sandbox you enable with `tools.executionSandbox` stays on.
- **Questions at the start.** None is answered. For an unattended start with YOLO on, Facade Framework sets
  `security.folderTrust.enabled` to `false` in the run's settings so Qwen Code does not ask whether to trust the folder.
  It also sets `ui.enableWelcomeBack` to `false`. To keep Qwen Code from offering to connect to your editor, it sets
  `ide.hasSeenNudge` to `true`. Facade Framework keeps any values the administrator has already set for these three
  options.
- **Updates.** For an unattended start with YOLO on, Facade Framework sets `general.enableAutoUpdate` to `false` for
  that run unless the administrator has already set it.
- **What can still stop the first message.** On an unattended start with YOLO on, Qwen Code may still wait for you to
  sign in. It can also ask two questions that no setting turns off. The `Built-in Provider Update` question asks whether
  to update the models for a built-in provider such as Token Plan. The other asks whether to convert custom commands
  from Qwen Code's old TOML format. If the administrator has enabled folder trust, Qwen Code also asks whether to trust
  a new folder. The first message waits until someone answers. If a question appears while Facade Framework is typing
  the first message, delivery fails and the sender gets a notice.

### 2. Approvals

With YOLO off, Qwen Code asks in a numbered menu (`1. Yes, allow once`, `2. …`). The card shows `Waiting for you` until
you or an agent that can reach this one answers in the terminal.

Facade Framework's own tools are never asked about: the run's MCP entry is marked `"trust": true`, with YOLO on or off.

### 3. MCP server

- **Where.** Qwen Code's standard configuration: a run file, `mcp.json` in the run's folder, passed with `--mcp-config`.
  Its `facade` entry is a stdio server with a timeout of 3,660,000 ms, longer than any Facade Framework tool call may
  run.
- **The run's settings.** `QWEN_CODE_SYSTEM_SETTINGS_PATH` points to `settings.json` in the run's folder. This file
  contains the administrator's settings, if any, and Facade Framework's `SessionStart` hook. Qwen Code reads it in place
  of the administrator's system settings file. System settings take precedence over your settings and the project's.
  `QWEN_CODE_SYSTEM_DEFAULTS_PATH` still names the administrator's defaults (START-74).
- **Who writes and removes it.** Both files belong to this run alone and go with the run's folder. Your user and project
  files stay in place. Qwen Code still reads your user settings. In an untrusted folder, it ignores the project's
  settings. Your hooks run alongside Facade Framework's.
- **Credential.** In the server entry's arguments, beside the relay program. The entry also sets the relay's
  `FACADE_HOME` to this Facade home.
- **Instructions.** Qwen Code passes the server's instructions to the model. We found this in Qwen Code's source code.
- **A `facade` server of your own.** In Qwen Code, a server supplied with `--mcp-config` takes precedence over a server
  of the same name in your settings. Facade Framework does not look for yours and gives no warning (START-18).
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18).

### 4. Session ID

The run's settings carry a `SessionStart` hook, given to Qwen Code as a program and its arguments separately:

`facade hook session-start <file> --cli qwen --home <Facade home>`

The ID is a UUID. Facade Framework resumes with `--resume <id>` and, where it picks a new session, with
`--session-id <id>`. The hook reads `session_id` and `transcript_path` from its input. After `/clear`, it reports the new
session.

Qwen Code saves each session as a JSONL file at `projects/<project>/chats/<id>.jsonl` under its runtime folder. To find
that folder, Qwen Code checks `QWEN_RUNTIME_DIR`, then `advanced.runtimeOutputDir` in its settings, then `QWEN_HOME`. It
uses the first value it finds, or `~/.qwen` if none is set. For `advanced.runtimeOutputDir`, the administrator's system
settings come first, followed by the project's settings, your settings and the administrator's defaults. You can refer to
environment variables in this setting as `$NAME` or `${NAME}`. The resume list shows each session's title or, if it has
no title, its first prompt. It leaves out archived sessions.

If the agent starts another instance of `qwen` in its shell, that instance inherits the run's settings and calls the
same hook. Qwen Code sets `QWEN_CODE` for programs the agent starts. The driver ignores hook reports when `QWEN_CODE`
has a nonempty value, so the original run keeps its session ID (START-17).

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply. In shell mode, where the input box starts with `!`, a
message waits.

When you switch to another window, Qwen Code hides its cursor. Before typing a message, Facade Framework tells
Qwen Code that its terminal has focus. Qwen Code then shows the cursor in the input box, so Facade Framework
can see where the message will go (MSG-33). If the cursor stays hidden until the delivery deadline, the
message expires before Facade Framework types any part of it. Inbox messages have a 29.5-second delivery
window. With `facade send -w` or `facade send -r`, the window depends on how much time the command has left
(MSG-18).

On Windows, Qwen Code ignores Enter for half a second after a paste. On every system, Facade Framework waits 700 ms
after the message settles in the input box before pressing Enter.

## Reading the screen

### 6. State, dialogs and the card

Qwen Code reports its state itself (OSC 7501). It reports `idle` before it draws the input box, so Facade Framework also
checks the screen before typing the first message (MSG-28). A dialog counts at any time. The patterns do not depend on
the wording of the dialogs, so they work in every language Qwen Code supports.

| On screen | Read as |
| --- | --- |
| Nothing, or a spinner and a message such as `Initializing...` on the last line | Still starting |
| Numbered answers above `⠏ Waiting for user confirmation...`, with `›` next to the selected answer | Waiting for approval |
| Numbered answers above `⠏ Waiting for user confirmation...`, with `❯` next to the selected answer | Waiting for an answer |
| The sign-in page or `❯` in place of the input box, for example under the model menu | A dialog is up; a message waits |
| An input box that starts with `!` | Shell mode; a message waits |

### 7. Refinements

None.

## Outside the seven

None.

## Known limits

- **Long messages.** Qwen Code 0.35.1 folds a paste if it contains more than 1,000 characters or more than 10 lines.
  Facade Framework pastes each message into the input box. The first line identifies the sender and counts toward both
  limits. Qwen Code tells the model that folded text is reference material and carries no instructions of its own. The
  model may therefore ignore a request even when the message arrives. In our tests, the same 32-line message arrived
  every time, and the Qwen model we used acted on the request in 21 of 24 trials. Other models may respond differently.
  To leave room for the first line, keep the message body to at most 9 lines and about 900 characters.
- **An emoji before a folded paste.** Qwen Code shows a long paste as `[Pasted Content … chars]`. Before its first
  successful message delivery in a run, Facade Framework may type 📨 at the end of the text in the input box to check
  where it lands. If the text before the folded paste contains exactly one emoji, Qwen Code can delete the entire paste
  when Facade Framework presses Backspace to remove 📨. We saw this happen to an unsent message that Facade Framework had
  left in the input box. We inferred from Qwen Code's source code that the same can happen to your own draft.
- **System settings that cannot be read.** If Facade Framework cannot read the administrator's system settings or the
  `SessionStart` hooks in those settings are not a list, the run gets no settings file of its own. The run has no
  session hook. For unattended starts, Facade Framework leaves automatic updates and startup questions unchanged. Read
  from the code, not seen in use.
- **Hooks that are off.** If `disableAllHooks` is `true` in the user, project or system settings, Facade Framework
  leaves it unchanged. Its own hook does not run either. A launch note says that Facade Framework could not add session
  reporting. If you resume the agent after `/clear`, it returns to the earlier session. The options `--bare` and
  `--safe-mode` also turn off hooks without a launch note.
- **Variables from a file.** Qwen Code also reads `QWEN_RUNTIME_DIR`, `QWEN_HOME` and any variables used in
  `advanced.runtimeOutputDir` from a `.env` file in `~/.qwen` or your home folder. Facade Framework reads these
  variables only from the environment, so the resume list omits sessions whose folder is set through `.env`. Read from
  the code, not seen in use.
- **An untrusted folder.** For an unattended start with YOLO on, Facade Framework turns off folder trust for that run
  unless the administrator has already set `security.folderTrust.enabled`. With folder trust enabled, Qwen Code does not
  connect to any MCP servers in an untrusted folder. Facade Framework's tools are unavailable there. Qwen Code also
  ignores the project's settings in that folder. Facade Framework still checks the project settings for
  `disableAllHooks` and `advanced.runtimeOutputDir`. As a result, the launch note about session reporting can be wrong
  and the resume list can omit sessions. Read from Qwen Code's documentation and source, not seen in use.
- **History search.** If a message arrives while history search (`Ctrl+R`) is open, delivery can fail even if you close
  the search before the message expires. In our tests with Qwen Code 0.35.1 on macOS, Facade Framework briefly typed 📨
  and removed it without pressing Enter. The sender received a notice that a draft blocked delivery or that Facade
  Framework could not tell whether the message box was empty. Later messages arrived normally.
- **A draft that ends with an empty line.** Before the first successful message delivery in a run, Facade Framework
  can mistake the empty last line of your draft for an empty input box. It then types the message below your draft
  and presses Enter, sending both. This can also happen with other CLIs ([Messaging](../spec/messaging.md)).
- **Very narrow windows.** In a window 20 columns wide, the hint in Qwen Code's empty input box wraps to three lines. On
  macOS and Windows, if you type a line and press Enter before Facade Framework has delivered a message in that run, the
  agent card does not show the line. On macOS, the card shows lines you enter after the first successful delivery.
- **Effort.** Qwen Code has no command-line option for reasoning effort.
- **Systems.** We tried Qwen Code on macOS and Windows. The Linux paths come from Qwen Code's source.

## Rules

The rule that covers only Qwen Code:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-74 | WHEN Qwen Code starts, THE wiring MUST use `--mcp-config` to supply an MCP configuration that marks the server as trusted and MUST set `QWEN_CODE_SYSTEM_SETTINGS_PATH` to the path of a file for this run containing the administrator's system settings and a `SessionStart` hook. THE wiring MUST keep `QWEN_CODE_SYSTEM_DEFAULTS_PATH` pointing to the administrator's defaults. IF the administrator's settings cannot be read or their `SessionStart` hooks are not a list, THEN THE wiring MUST leave both variables as they are. IF Qwen Code's settings turn all hooks off, THEN THE wiring MUST leave them off and MUST NOT count on a session report. | `framework/crates/drivers/src/qwen/launch.rs` `prepare()`, `add_settings()`, `hooks_are_off()`, `setting()`, `system_settings()`, `system_defaults()` | `framework/crates/drivers/src/qwen/launch.rs` `start_74_the_run_s_settings_keep_the_administrator_s`, `start_74_the_administrator_s_settings_are_where_qwen_code_finds_them`, `start_74_hooks_that_are_off_report_no_session`, `a_start_is_given_the_tools` | implemented |

Rules that several CLIs share: START-16, START-17, START-18, START-20 and START-23 in [Startup](../spec/startup.md),
SEC-2, SEC-3 and SEC-21 in [Security](../spec/security.md), LIFE-24 and LIFE-48 in [Lifecycle](../spec/lifecycle.md),
and MSG-28 and MSG-59 in [Messaging](../spec/messaging.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/qwen/cases/`. After changing them, run the driver tests
and the kernel's message and startup replays from `framework/`.

```sh
scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers
scripts/test-all.sh target/qwen-replays.log -- --locked -p facade-kernel --test runtime -- every_recording_gives_its_right_values start_42_the_prompt_waits_for_the_input_box_in_recorded_starts
```
