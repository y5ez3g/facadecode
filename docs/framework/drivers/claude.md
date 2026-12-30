# Claude Code

This page describes how Facade Framework starts Claude Code, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/claude/`. What holds for every CLI is not repeated here:
the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Claude Code 2.1.358, with the trust question also
recorded at 2.1.339 in a 40-column terminal.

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

The command is `claude`, or the program that your entry names. Your chosen model goes with `--model`, your chosen effort
with `--effort`.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Nothing added. Claude Code asks for approvals as you set it up, keeps its sandbox, runs its autoupdater, and asks its trust question. |
| YOLO on, started in front of you | `--dangerously-skip-permissions`, and the sandbox off in the run's `--settings`. The trust question and the warning about that mode stay yours. |
| YOLO on, in the background or by an agent | The same, plus the settings below, the autoupdater off, and the trust question answered once for this start. |

- **Sandbox.** With YOLO on, the run's `--settings` carries `"sandbox": {"enabled": false}`, merged into your own
  `--settings` when you gave one as a JSON object.
- **Questions at the start.** Claude Code asks: “Trust this folder?” (2.1.358; 2.1.339 asks “Quick safety check: Is this
  a project you created or one you trust?”). The trusting answer is “Yes, I trust this folder”. A person answers it in
  the terminal. For an unattended launch with YOLO on, Facade Framework also uses `--settings` to skip the warning and
  approve the enabled MCP servers in the project's .mcp.json. It answers the folder trust question. The answer is
  pressed once, for this start, and never again.
- **Updates.** With YOLO on and nobody there, `DISABLE_AUTOUPDATER=1` is set for the run.
- **What can still stop the first message.** With YOLO on, Claude Code can still pause during unattended startup to ask
  whether to read files that `CLAUDE.md` imports from outside the project folder or whether to use the Chrome extension.

### 2. Approvals

With YOLO off, Claude Code asks for approval before tools that need it, in its own menus. The card shows
`Waiting for you` until you or an agent that can reach this one answers in the terminal.

Facade Framework's own tools are never asked about: the run passes `--allowedTools mcp__facade`, with YOLO on or off.

### 3. MCP server

- **Where.** Claude Code's standard configuration: a run file, `mcp.json` in the run's folder, passed with
  `--mcp-config`, after your own `--mcp-config` files. The run's `--settings` also lists `facade` in
  `disabledMcpjsonServers`, which turns off a `facade` server in the project's `.mcp.json`; the run has its own, and
  Claude Code would otherwise stop to ask about it.
- **Who writes and removes it.** The file belongs to this run alone and goes with the run's folder. Nothing is written
  into your projects or your Claude Code settings.
- **Credential.** In the server entry's arguments, beside the relay program. The entry also sets the relay's
  `FACADE_HOME` to this Facade home.
- **Instructions.** The model reads the server's instructions.
- **A `facade` server of your own.** Claude Code gives the run's server priority. Facade Framework does not look for
  yours and gives no warning (START-18).
- **When there are no tools.** If `facade-mcp` is missing, the run starts without Facade Framework's tools, and a launch
  note says why (START-18).

### 4. Session ID

Claude Code reports its session from a `SessionStart` hook in the run's `--settings`:

`facade hook session-start <file> --cli claude --home <Facade home>`

The hook command is one shell word sequence; Claude Code runs hooks in a POSIX shell even on Windows. Facade Framework
adds the hook to your own `--settings` when you gave one as a JSON object, and merges its own settings into it. Hooks
from Claude Code background jobs, marked by a nonempty `CLAUDE_JOB_DIR`, are ignored, so a job cannot move the run's
recorded session.

The ID is a UUID. Facade Framework resumes with `--resume <id>` and, where it picks a new session, with
`--session-id <id>`. Claude Code keeps each session as a JSONL transcript in `~/.claude/projects/<project>/<id>.jsonl`
(`CLAUDE_CONFIG_DIR` replaces `~/.claude`), and the resume list reads its titles from the transcript's `customTitle`
records. The hook reads `session_id` and `transcript_path` from its input.

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply. In shell mode, where a line ends with `! for shell mode`,
a message waits.

## Reading the screen

### 6. State, dialogs and the card

Claude Code reports its state itself. Its input box stands between two `─` rules, with a `❯` prompt; the cursor rests in
the box. The reader also recognizes:

| On screen | Read as |
| --- | --- |
| `Not logged in · run /login` beside the input box, or with no input box | Waiting for sign-in (`Waiting for you`) |
| A `❯ 1. Yes` / `❯ 2. No` menu | Waiting for approval |
| `Select login method:` with Claude account, Anthropic or 3rd-party choices | Waiting for sign-in |
| `Choose the text style that looks best with your terminal` | A question (`Waiting for you`) |
| `enter to confirm · esc to …`, `esc to cancel · tab to amend`, or `! for shell mode` at the bottom | A dialog is up; a message waits |

The sign-in notice counts only beside the input box: the same words quoted in the conversation or in your draft are not
a wait (MSG-59).

### 7. Refinements

- **Status glyph.** When the terminal accepts Claude Code's status reports, Claude Code leaves its glyph out of the
  window title. Facade Framework puts one back: `◐` and `◑` alternate while the agent works, `✳` while it rests. Without
  it, a window title would show no state at all.
- **Background work.** Claude Code reports `working` while work it left in the background outlives its turn, naming it
  in the report (“2 tasks still running”). That report is read as idle, not working: the turn has ended, and the card
  must not claim the agent is still answering.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if Claude Code started it directly (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |

## Known limits

- **Settings that cannot be merged.** If your `--settings` value is not a JSON object, or you gave several, Claude Code
  gets no YOLO settings and reports no session changes (START-25). A launch note warns that session reporting is
  unavailable. Claude Code may then ask about a `facade` server in the project's `.mcp.json`.
- **Restored text.** Text of a restored conversation can be taken for the question at the start. See “Restored text can
  be mistaken for a startup question” in [Startup](../spec/startup.md#not-done).
- **Claude Code's other startup questions.** With YOLO on, Claude Code can still pause during unattended startup to ask
  whether to read files that `CLAUDE.md` imports from outside the project folder or whether to use the Chrome extension.
  Facade Framework does not answer either.

## Rules

The rule that covers only Claude Code:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-25 | WHEN Claude Code starts, THE wiring MUST add the run's `--mcp-config` after the person's, `--allowedTools mcp__facade` and one inline `--settings`; IF the person's `--settings` is not a JSON object, THEN it MUST add no `--settings`. For an unattended launch with YOLO on, THE `--settings` MUST also set `skipDangerousModePermissionPrompt=true` and `enableAllProjectMcpServers=true`. | `framework/crates/drivers/src/claude/launch.rs` `prepare()`, `framework/crates/drivers/src/claude/launch.rs` `hooks()` | `framework/crates/drivers/src/claude/launch.rs` `claude_gets_a_server_file_of_the_run_its_tools_allowed_and_no_project_facade_server`, `framework/crates/drivers/src/claude/launch.rs` `claude_settings_facade_cannot_read_start_unchanged_without_a_hook`, `framework/crates/drivers/src/claude/launch.rs` `yolo_s_run_settings_join_the_person_s_own` | implemented |

Rules that several CLIs share: START-17, START-18, START-20 and START-23 in [Startup](../spec/startup.md), SEC-2, SEC-3,
SEC-4 and SEC-21 in [Security](../spec/security.md) and LIFE-24 and LIFE-48 in [Lifecycle](../spec/lifecycle.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/claude/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
