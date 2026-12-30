# Antigravity

This page describes how Facade Framework starts Antigravity, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/agy/`. What holds for every CLI is not repeated here: the
start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run credential
in [Security](../spec/security.md). Recordings come from Antigravity 1.5.30 and 1.6.5.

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

The command is `agy`, or the program that your entry names. Facade Framework passes
`--settings <run folder>/settings.json`, `--add-dir <run folder>/agy-plugin`, your `--model` and, for a chosen effort,
`--effort <effort>`. To resume, it passes `--conversation <id>`.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. Antigravity asks as you set it up. |
| YOLO on, started in front of you | `--mode accept-edits --dangerously-skip-permissions`, and the terminal sandbox off in the run's settings. |
| YOLO on, in the background or by an agent | The same, plus the workspace trusted in the run's settings and `AGY_CLI_DISABLE_AUTO_UPDATE=true`. |

- **Questions at the start.** For an unattended start with YOLO on, the run's settings trust the workspace folder. A
  person-started run keeps your setting.
- **Updates.** `AGY_CLI_DISABLE_AUTO_UPDATE=true` is set for an unattended start with YOLO on.
- **What can still stop the first message.** No question that we know of. If Antigravity needs a sign-in, it waits for
  you.

### 2. Approvals

With YOLO off, Antigravity asks as you set it up. The card shows `Waiting for you` until you or an agent that can reach
this one answers in the terminal.

Facade Framework's own tools are never asked about: the run's settings allow `mcp(facaderun_facade/*)`, every tool of
the run's server and nothing else, on top of your own rules.

### 3. MCP server

Antigravity reads MCP servers only from plugins and its global configuration, and names a plugin's server after the
plugin.

- **Where.** In the run's plugin, named `facaderun`, in `<run folder>/agy-plugin/.agents/plugins/facaderun/`, passed
  with `--add-dir`, so the run's server is `facaderun_facade`.
- **Who writes and removes it.** The plugin, its manifest and the run's settings file are in the run's private folder,
  written for this run and gone when the run's folder goes. Nothing is written in your workspace folder.
- **Credential.** The entry's command is the shared launcher for this installation's relay, with `FACADE_HOME` in its
  `env`. The run's credential reaches it through `FACADE_RUN_TOKEN` in Antigravity's environment; without the variable
  the launcher starts the relay for a guest.
- **Instructions.** The model reads none of the server's instructions: Antigravity stores the text on disk.
- **A `facade` server of your own.** A `facade` plugin of yours loads beside the run's plugin, as a second server named
  `facade_facade`. The model then sees two sets of tools, and yours acts as this agent where a call names the run's
  conversation. Facade Framework does not look for yours and gives no warning (START-18).
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18).
- **When the tools connect.** Antigravity connects to its MCP servers when the first turn begins or when its `/mcp`
  panel opens. A turn that begins before that runs without their tools to its end. So before the first message of every
  start and resume, the driver has `/mcp` typed, waits until the panel shows `facaderun_facade` ready and has the panel
  closed with Escape (START-47).

**What does not work instead.** Tried with Antigravity 1.6.5 on 2026-12-29, each time without `/mcp`:

- Waiting before the first message. After 20 seconds, no server had connected (one session).
- A text in the run's plugin that tells the model where the tools are. In the first turn, the model still did not call
  them and left the answer to a subagent (two sessions).
- A `PreInvocation` hook in the run's plugin that holds the first model call. The tools connected after 2.2 seconds and
  the hook returned after 2.7 seconds, but the model did not use them in the whole turn (one new conversation). A
  `SessionStart` hook was not tried.

Antigravity's documentation, change log and `--help` name no setting that makes the first turn wait.

### 4. Session ID

The run's settings set Antigravity's title command to a Facade Framework hook. The driver reads the conversation ID from
the title input, and your own title command still runs with the same input, so your title shows. The ID is a UUID. To
resume, Facade Framework passes `--conversation <id>`. Facade Framework also reads Antigravity's saved conversations for
the resume list.

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply. In Bash mode, which the bottom line names
(`activated bash mode`), a message waits.

## Reading the screen

### 6. State, dialogs and the card

Antigravity reports its state itself. The reader also recognizes:

| On screen | Read as |
| --- | --- |
| `Signing in...` as the last line | Still starting |
| A line of keys such as `↑/↓ navigate · enter select` | A dialog is up; a message waits |
| `activated bash mode` | Bash mode; a message waits |

### 7. Refinements

- **Checking your sign-in.** Antigravity can report that it is working while it checks your saved sign-in.
  If the last nonblank line shows the `Signing in...` spinner when the report arrives, the card keeps showing
  `Starting Antigravity…` (START-45). Once the spinner disappears, the next `Working` report takes effect
  immediately. Antigravity may ask you to sign in while the check is still in progress. That request pauses message
  delivery immediately. If a message is already in the input box, Facade Framework withholds Enter (MSG-30).

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Antigravity started it directly and each call names the run's conversation (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |
| An `instructions` hook in a plugin that version 0.1.0 or 0.1.1 wrote is still answered | A run that one of them started asks for its instructions that way | When such a run can no longer be resumed |

## Known limits

- **Settings that cannot be merged.** If Antigravity gets no run settings under START-28, it gets no YOLO settings and
  reports no session changes, and Facade Framework's tools lack their approval. A launch note warns that session
  reporting is unavailable.
- **Antigravity's sign-in check.** Antigravity shows `Signing in...` while it checks the saved sign-in. Facade Framework
  treats that screen as part of the start (START-45). If Antigravity shows the same line again after the person chooses
  a sign-in method, the agent shows Starting instead of Waiting for you. If Antigravity asks you to sign in later,
  the card may show the request only when Antigravity draws the sign-in screen. We identified this possibility
  by reading the code and have not seen it in use.
- **Work during the check.** If Antigravity begins a task while the sign-in spinner is still on the last
  nonblank line, the card can miss the start of that task. A resumed conversation or a start with an initial
  prompt could be affected. We have not seen this in a recording. If the work report arrives before the
  spinner appears, the card can still show `Working` during the check.

## Rules

The rules that cover only Antigravity:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-27 | WHEN Antigravity starts, THE daemon MUST place the run's plugin under `<run>/agy-plugin` and pass that folder to Antigravity with `--add-dir`, MUST write nothing to the workspace, MUST name the plugin `facaderun` and MUST pass the credential in `FACADE_RUN_TOKEN`. WHEN an instructions hook from an earlier version specifies an `instructions.md` file, THE Shell MUST read the file only if it is in the managed agent's sole run folder in the Facade home selected for that hook. | `framework/crates/drivers/src/agy/launch.rs` `place_plugin()`, `prepare()`, `framework/crates/facade/src/hooks.rs` `run()`, `framework/crates/drivers/src/agy/mod.rs` `on_hook()` | `framework/tests/tests/hooks.rs` `start_27_antigravity_s_instructions_come_only_from_its_own_run`, `framework/crates/drivers/src/agy/launch.rs` `an_isolated_plugin_uses_its_own_root_without_touching_user_arguments`, `antigravity_gets_the_plugin_and_its_tools_allowed_beside_the_person_s_own_rules` | implemented |
| START-28 | WHEN Antigravity starts, THE wiring MUST merge the person's settings and permission rules with Facade's into `<run>/settings.json`; IF something of the person's cannot be read, or on Windows their title command holds `"`, CR or LF, THEN it MUST add no run settings. | `framework/crates/drivers/src/agy/launch.rs` `merged()` | `framework/crates/drivers/src/agy/launch.rs` `antigravity_s_settings_reach_it_in_a_file_of_the_run_s_never_on_its_command_line`, `antigravity_reports_its_conversation_through_its_title_command_and_runs_the_person_s_own` | implemented |
| START-47 | WHEN Antigravity starts or resumes with Facade Framework's tools, THE driver MUST have `/mcp` typed only where the cursor's row up to the cursor, followed by the command, matches `own.panel.typed`, MUST require a new echo of it on the cursor's row for 200 ms before Enter, even if the row moves, and MUST have the panel closed with Escape once one complete frame shows the panel open and the run's server ready (START-73). WHILE the command or the panel remains on the screen, THE driver MUST keep messages waiting. | `framework/crates/drivers/src/agy/launch.rs` `start_keys()`, `framework/crates/drivers/src/agy/mod.rs` `ToolStart::input()`, `framework/crates/drivers/src/agy/agy.json` `own.panel` | `framework/crates/kernel/src/runtime/agent/readiness.rs` `start_47_only_a_new_stable_command_echo_authorizes_enter`, `start_47_a_sign_in_check_does_not_end_the_tool_start`, `framework/crates/drivers/src/agy/mod.rs` `start_47_a_command_counts_only_typed_over_the_row_it_changed`, `framework/crates/kernel/src/runtime/agent/actor/start.rs` `a_start_readies_antigravity_s_tools_before_its_first_turn`, `framework/tests/tests/mcp_runs.rs` `a_start_prompt_to_antigravity_goes_once_its_tools_are_ready` | implemented |

Facts that the table does not state:

- **START-27** Antigravity reads MCP servers only from plugins and its global configuration. The model's prompt includes
  plugin rules but omits MCP server instructions, so its model reads none of the managed text.
- **START-47** While Antigravity checks the saved sign-in, its screen has no input box, and the driver waits. A
  completion list may show the command elsewhere, so only a new echo on the cursor's row counts. If the time limit
  passes, the person can type again; messages still wait while the command or the panel remains.

Rules that several CLIs share: START-18, START-20, START-45 and START-73 in [Startup](../spec/startup.md) and SEC-2,
SEC-3 and SEC-21 in [Security](../spec/security.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/agy/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
