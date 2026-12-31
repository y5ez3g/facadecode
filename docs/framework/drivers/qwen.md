# Qwen Code

This page describes how Facade Framework starts Qwen Code, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/qwen/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Qwen Code 0.35.0 on macOS.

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

The command is `qwen`, or the program that your entry names. Your chosen model goes with `--model`. Facade Framework
passes no effort, and choosing one is an error. Set it in Qwen Code's own settings.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. Qwen Code asks for approvals as you set it up, keeps its sandbox, and updates itself. |
| YOLO on, started in front of you | `--yolo` and `QWEN_SANDBOX=false`. Questions at the start and updates stay as you left them. |
| YOLO on, in the background or by an agent | The same, plus updates and the questions at the start turned off, in the run's settings. |

- **Sandbox.** `QWEN_SANDBOX=false` goes over `--sandbox` and the sandbox in your settings.
- **Questions at the start.** None is answered. For an unattended start with YOLO on, Facade Framework sets
  `security.folderTrust.enabled` to `false` in the run's settings so Qwen Code does not ask whether to trust the folder.
  It also sets `ui.enableWelcomeBack` to `false`. To keep Qwen Code from offering to connect to your editor, it sets
  `ide.hasSeenNudge` to `true`. Facade Framework keeps any values the administrator has already set for these three
  options.
- **Updates.** For an unattended start with YOLO on, Facade Framework sets `general.enableAutoUpdate` to `false` for
  that run unless the administrator has already set it.
- **What can still stop the first message.** Qwen Code can ask whether to use an MCP server that the project's
  `.mcp.json` or `.qwen/settings.json` brings. If it needs a sign-in, it waits for you.

### 2. Approvals

With YOLO off, Qwen Code asks in a numbered menu (`1. Yes, allow once`, `2. …`). The card shows `Waiting for you` until
you or an agent that can reach this one answers in the terminal.

Facade Framework's own tools are never asked about: the run's MCP entry is marked `"trust": true`, with YOLO on or off.

### 3. MCP server

- **Where.** Qwen Code's standard configuration: a run file, `mcp.json` in the run's folder, passed with `--mcp-config`.
  Its `facade` entry is a stdio server with a timeout of 3,660,000 ms, longer than any Facade Framework tool call may
  run.
- **The run's settings.** A run file `settings.json` in the run's folder takes the place of the administrator's system
  settings, the scope that goes over yours and the project's. `QWEN_CODE_SYSTEM_SETTINGS_PATH` names it. It holds the
  administrator's settings, if there are any, with Facade Framework's `SessionStart` hook added.
  `QWEN_CODE_SYSTEM_DEFAULTS_PATH` still names the administrator's defaults (START-74).
- **Who writes and removes it.** Both files belong to this run alone and go with the run's folder. Your own user and
  project files stay in place, and Qwen Code still reads them. Your own hooks run beside Facade Framework's.
- **Credential.** In the server entry's arguments, beside the relay program. The entry also sets the relay's
  `FACADE_HOME` to this Facade home.
- **Instructions.** Qwen Code gives the server's instructions to the model. Read from its code.
- **A `facade` server of your own.** Qwen Code's own order decides: a server from `--mcp-config` goes over one of the
  same name in your settings. Facade Framework does not look for yours and gives no warning (START-18).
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

If the agent runs `qwen` itself in its shell, that Qwen Code inherits the run's settings and calls the same hook. The
driver ignores a hook whose environment has a nonempty `QWEN_CODE`, which Qwen Code sets for what its agent runs
(START-17). The run's session stays recorded.

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply. In shell mode, where the input box starts with `!`, a
message waits.

On Windows, Qwen Code ignores Enter for half a second after a paste. On every system, Facade Framework waits 700 ms
after the message settles in the input box before pressing Enter.

## Reading the screen

### 6. State, dialogs and the card

Qwen Code reports its state itself (OSC 7501). It reports `idle` before it draws its input box, so the screen also
decides when the first message can go in (MSG-28). A dialog counts at any time. The patterns use no words of the
dialogs, so they hold in each of Qwen Code's languages.

| On screen | Read as |
| --- | --- |
| Nothing, or a spinner with its words as the last line, such as `Initializing...` | Still starting |
| Numbered answers with `›` at the selected one, over `⠏ Waiting for user confirmation...` | Waiting for approval |
| Numbered answers with `❯` at the selected one, over `⠏ Waiting for user confirmation...` | Waiting for an answer |
| `❯` in place of the input box, as under the model menu, or the sign-in page | A dialog is up; a message waits |
| An input box that starts with `!` | Shell mode; a message waits |

### 7. Refinements

None.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Qwen Code started it directly (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |

## Known limits

- **System settings that cannot be read.** If the administrator's settings cannot be read, or their `SessionStart` hooks
  are not a list, the run gets no settings of its own. It then has no session hook, and an unattended start keeps Qwen
  Code's updates and its questions at the start. Read from the code, not seen in use.
- **Hooks that are off.** If `disableAllHooks` is `true` in your settings, the project's or the administrator's, Facade
  Framework leaves it so, and its own hook does not run either. A launch note then says that Facade Framework could not
  add session reporting. After `/clear`, a resume still continues the earlier session. The options `--bare` and
  `--safe-mode` turn hooks off too, without a note.
- **Variables from a file.** Qwen Code also reads `QWEN_RUNTIME_DIR`, `QWEN_HOME` and the variables of the setting above
  from a `.env` file in `~/.qwen` or in your home folder. Facade Framework reads only the environment, so the resume
  list misses sessions whose folder is set that way. Read from the code, not seen in use.
- **A folder that you did not trust.** If you turned folder trust on, Qwen Code connects to no MCP server in a folder
  that is not trusted. A run there has no Facade Framework tools, except an unattended start with YOLO on. Read from
  Qwen Code's documentation, not seen in use.
- **Effort.** Qwen Code has no option for it on its command line.
- **Systems.** Qwen Code was tried on macOS only. The paths for Linux and Windows come from its code.

## Rules

The rule that covers only Qwen Code:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-74 | WHEN Qwen Code starts, THE wiring MUST use `--mcp-config` to supply an MCP configuration that marks the server as trusted, and MUST name with `QWEN_CODE_SYSTEM_SETTINGS_PATH` a file of the run that holds the administrator's system settings and a `SessionStart` hook. THE wiring MUST keep `QWEN_CODE_SYSTEM_DEFAULTS_PATH` on the administrator's defaults. IF the administrator's settings cannot be read or their `SessionStart` hooks are not a list, THEN THE wiring MUST leave both variables as they are. IF Qwen Code's settings turn all hooks off, THEN THE wiring MUST leave them off and MUST NOT count on a session report. | `framework/crates/drivers/src/qwen/launch.rs` `prepare()`, `add_settings()`, `hooks_are_off()`, `setting()`, `system_settings()`, `system_defaults()` | `framework/crates/drivers/src/qwen/launch.rs` `start_74_the_run_s_settings_keep_the_administrator_s`, `start_74_the_administrator_s_settings_are_where_qwen_code_finds_them`, `start_74_hooks_that_are_off_report_no_session`, `a_start_is_given_the_tools` | implemented |

Rules that several CLIs share: START-16, START-17, START-18, START-20 and START-23 in [Startup](../spec/startup.md),
SEC-2, SEC-3 and SEC-21 in [Security](../spec/security.md), LIFE-24 and LIFE-48 in [Lifecycle](../spec/lifecycle.md),
and MSG-28 and MSG-59 in [Messaging](../spec/messaging.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/qwen/cases/`. After a change there, run in `framework/`:

```sh
scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers
scripts/test-all.sh target/qwen-replays.log -- --locked -p facade-kernel --test runtime -- every_recording_gives_its_right_values start_42_the_prompt_waits_for_the_input_box_in_recorded_starts
```
