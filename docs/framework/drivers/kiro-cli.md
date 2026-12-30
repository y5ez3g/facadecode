# Kiro

This page describes how Facade Framework starts Kiro, sends it messages and reads its screen.

Read this page before you change `framework/crates/drivers/src/kiro-cli/`. What holds for every CLI is not repeated
here: the start sequence is in [Startup](../spec/startup.md), sending in [Messaging](../spec/messaging.md), and the run
credential in [Security](../spec/security.md). Recordings come from Kiro 3.8.1 and 3.6.2.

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

The command is `kiro-cli chat --v3`. Facade Framework's tools and its session hook both live in an agent file, which
only V3 reads. If you have Kiro's automatic agent upgrade on, Kiro may replace your V2 agent configuration with a V3 one
and keep a backup.

Your chosen model goes with `--model`, your chosen effort with `--effort`.

### 1. YOLO

| How the agent starts | What the launch gets |
| --- | --- |
| YOLO off, whoever starts it | Neither YOLO option. Kiro asks for approvals as you set it up. |
| YOLO on, started in front of you | `--trust-all-tools`. Kiro then warns once itself, and that warning stays yours to accept. |
| YOLO on, in the background or by an agent | The same, plus `--trust-workspace`, and the warning answered once for this start. |

- **Sandbox.** No sandbox option is passed. `--trust-workspace` trusts the folder for this run. A sandbox you enabled in
  Kiro yourself stays on: no one-time switch for it was found.
- **Questions at the start.** With `--trust-all-tools`, Kiro warns: “Warning: Kiro is running in trust all tools mode”,
  and asks you to accept it (“By proceeding, you confirm that you understand the risks and accept responsibility …”). A
  person chooses “Yes, I accept”, or “Yes, and don't ask again”. An unattended start with YOLO on selects “Yes, I
  accept” once; Kiro has no option that turns the warning off.
- **Updates.** With YOLO on and nobody there, `KIRO_NO_AUTO_UPDATE=1` is set for the run. The variable is not in Kiro's
  public documentation; the documented setting is `app.disableAutoupdates`.
- **What can still stop the first message.** No question that we know of, once the warning above is answered. If Kiro
  needs a sign-in, it waits for you.
- **What Kiro still asks with YOLO on.** Even with `--trust-all-tools` and `--trust-workspace` given, Kiro still asks
  before writing to `.git/**` and `.vscode/**`, and to `agents`, `hooks`, `workflows` and `powers` inside `.kiro`. These
  can come up during work, not only at the start. Facade Framework answers none of them.

### 2. Approvals

With YOLO off, Kiro asks as usual (`Allow once`, `Deny once`). The card shows `Waiting for you` until you or an agent
that can reach this one answers in the terminal.

Facade Framework's own tools are never asked about: the shared agent file carries a rule that allows `facade/*`.

### 3. MCP server

- **Where.** In an agent file: Facade Framework passes `--agent facade` and puts `.kiro/agents/facade.json` in the
  project. The file defines the `facade` server, allows its tools (`facade/*`), and carries the session hook.
- **Who writes and removes it.** Facade Framework writes the whole file, and Kiro runs in that folder share it. The
  first run writes it, the last run to end removes it — only if Facade Framework created it and its contents are
  unchanged. If `.kiro/agents` and `.kiro` are then empty, they go too.
- **Credential.** The file holds no credential and no agent number; the credential travels in the environment variable
  `FACADE_RUN_TOKEN`. So a Kiro you start yourself in that folder cannot use Facade Framework's tools.
- **Instructions.** The model reads the server's instructions (START-36).
- **A `facade` server of your own.** The run uses Facade Framework's own agent and the `facade` server in it. Facade
  Framework does not look for yours and gives no warning (START-18).
- **When there are no tools.** Facade Framework's tools come with its own agent. If you chose an agent, a profile or a
  mode, the run keeps yours and gets no tools. That covers `--agent`, `--profile`, `--mode`, the variable `KIRO_MODE`
  and `chat.defaultAgent` in Kiro's settings. The run also gets none if `.kiro/agents/facade.json` is a symbolic link or
  a file that Facade Framework did not write, which it leaves alone, if a run from another Facade home uses the file, or
  if `facade-mcp` is missing. A launch note says why (START-18, START-36).

### 4. Session ID

The agent file carries a `SessionStart` hook:

`facade hook session-start --cli kiro-cli --home <Facade home>`

The hook first checks that the environment variable `FACADE_RUN` points at this run's folder; only then does it record
the session. A Kiro you start yourself has no such variable, so it cannot record into a run. The ID is `sess_` plus a
lowercase UUID, and Facade Framework resumes with `--resume-id <id>`. On a resume, where you gave no `--agent`,
`--profile` or `--mode`, Facade Framework reads the agent saved with that session: where it is `facade`, or the older
name `facade-` plus 16 lowercase hex digits, the resumed run gets its tools again (START-60). At startup and for each
new conversation, Kiro also reports the session's resume command to the terminal (OSC 7577). When Kiro uses the shared
`facade` agent, Facade Framework can read the ID from that command or the `SessionStart` hook (START-16). If you choose
your own Kiro profile, Facade Framework gets the ID only from the reported command.

Kiro keeps each session in a folder of its own under `~/.kiro/sessions/` (`KIRO_HOME` replaces that folder), with a
`session.json` holding its title and times, which the resume list reads.

Basis: Kiro's documentation describes agent files carrying hooks and the `SessionStart` event. The `session_id` field is
documented only under another hook; here it was measured, on the recordings above.

## Typing

### 5. Delivery

The general rules in [Messaging](../spec/messaging.md) apply. A message also waits in two cases of Kiro's own:

- Kiro is in shell mode, where the input line begins with `› !`;
- a command is still running, and the screen shows `• Running...`.

## Reading the screen

### 6. State, dialogs and the card

Kiro's own state reports (OSC 7501) are heard first. Before Kiro reports, the screen is read:

| On screen | Read as |
| --- | --- |
| `Initializing · type to queue a message` | Still starting |
| `Thinking…`, or the input box says `Kiro is working · …` | Working |
| `You are not logged in. Login now?` | Waiting for sign-in |
| The trust-all-tools warning, or a `Trust, continue` / `Don't trust, exit` menu | Waiting for approval |
| An `Allow once`, `Deny once`, `Create allow…` or `Create deny…` menu | Waiting for approval |
| A key-hint line at the bottom, such as `esc to cancel · ↑↓ to navigate · ↵ to select` | A dialog is up; a message waits |
| None of these, with the input box there | Idle |

Kiro shows no cursor, but its place rests in the input box. The input box is recognized by a line beginning `›` or `>`.
Placeholder text in the box, such as `ask a question or describe a task`, is not your writing and does not appear on the
card.

### 7. Refinements

None.

## Outside the seven

| Still done | Why it stays | When it can go |
| --- | --- | --- |
| A relay without the run's credential acts as this agent only if exactly `bun` and then `node` stand between Kiro and the relay (SEC-25) | A `facade` server that you set up yourself starts such a relay. Without the check, its calls would count as a guest's. | Stays |
| Agent files and hooks that version 0.1.0 or 0.1.1 wrote are still recognized | A run that one of them started can still be going | When such a run can no longer be resumed |

## Known limits

- **Restored text.** Text of a restored conversation can be taken for the question at the start. See “Restored text can
  be mistaken for a startup question” in [Startup](../spec/startup.md#not-done).
- **Another Kiro in the same folder.** If the agent starts another Kiro session with the `facade` agent in the same
  folder, that session can inherit `FACADE_RUN`. The hook can then write the second session's ID to this run's session
  file. Read from the code, not seen in use.
- **Another agent named `facade`.** If you define one in a different file in the same folder, Facade Framework does not
  detect the conflict.
- **A run with an agent of your own** still counts as using the shared file. The file stays until that run ends too.
- **The shared file, sending and the card.** See “Known limits of shared project entries” in
  [Startup](../spec/startup.md#not-done), and the limits in [Messaging](../spec/messaging.md#not-done).

## Rules

The rules that cover only Kiro:

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| START-36 | WHEN Kiro starts with no agent, profile, mode or default agent selected, THE CLI's driver MUST select `--agent facade` and supply the shared `.kiro/agents/facade.json` as in START-39. THE agent MUST give the model the MCP server's instructions and include a `SessionStart` hook. THE CLI's driver MUST set `FACADE_RUN` in Kiro's environment to the path of the run's folder. THE hook MUST first locate the managed agent's sole run folder in the Facade home specified by the hook command. WHERE the hook command names the CLI, THE hook MUST record the session only if `FACADE_RUN` points to that folder. WHERE a hook command from Facade Framework 0.1.0 or 0.1.1 omits the CLI's name, THE hook MUST record the session without checking `FACADE_RUN`. IF the person selected a profile or mode, THEN Kiro MUST start without Facade's tools. | `framework/crates/drivers/src/kiro-cli/launch.rs` `takes_shared_agent()`, `prepare()`, `framework/crates/drivers/src/kiro-cli/tools.rs` `agent()`, `framework/crates/drivers/src/kiro-cli/mod.rs` `on_hook()`, `framework/crates/facade/src/hooks.rs` `run()` | `framework/crates/drivers/src/kiro-cli/launch.rs` `runs_select_the_shared_agent_and_carry_their_own_credentials`, `framework/crates/drivers/src/kiro-cli/tools.rs` `the_shared_agent_goes_in_and_comes_out`, `framework/crates/drivers/src/kiro-cli/mod.rs` `start_36_the_shared_hook_reports_only_to_the_run_its_environment_names`, `framework/tests/tests/hooks.rs` `start_36_kiro_s_shared_hook_reports_only_for_the_run_its_folder_names`, `framework/tests/tests/providers.rs` `two_kiro_runs_in_one_folder_share_one_facade_agent`, `kiro_uses_the_agent_selected_in_workspace_settings` | implemented |
| START-60 | WHEN Kiro resumes, THE CLI's driver MUST read the saved profile only where the person gave no `--agent`, `--profile` or `--mode`. WHERE the saved name is `facade` or the legacy `facade-<16 lowercase hex digits>`, THE CLI's driver MUST select `--agent facade` if it can supply the shared entry. | `framework/crates/drivers/src/kiro-cli/launch.rs` `takes_shared_agent()`, `managed_profile()`, `prepare()` | `framework/crates/drivers/src/kiro-cli/launch.rs` `a_resume_reads_the_saved_profile_only_without_the_person_s_choice`, `framework/tests/tests/providers.rs` `a_kiro_session_can_recreate_its_facade_profile_under_a_new_agent` | implemented |

Facts that the table does not state:

- **START-36** A nonempty `KIRO_MODE` or `chat.defaultAgent` counts as a selection. In Kiro's CLI settings, the project
  value of `chat.defaultAgent` overrides the person's default even when empty. Without the shared agent, the run has no
  session hook.

Rules that several CLIs share: START-18, START-20 and START-39 in [Startup](../spec/startup.md) and SEC-2, SEC-3, SEC-4,
SEC-21, SEC-42 and SEC-43 in [Security](../spec/security.md).

## Recordings and tests

The recordings are in `framework/crates/drivers/src/kiro-cli/cases/`. After a change there, run in `framework/`:
`scripts/test-all.sh target/drivers.log -- --locked -p facade-drivers`.
