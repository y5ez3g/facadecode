# Shell

## Guide

The Shell is the `facade` command of Facade Framework. This document is its interface: every public command and
option, the forms of help, the exit codes, which output goes to standard output and which to standard error, and
the environment variables the Shell reads or Facade Framework sets. What a command does to agents, messages,
terminals and machines is specified in the behavior specs: [startup](../startup.md),
[messaging](../messaging.md), [terminals](../terminals.md), [network](../network.md),
[lifecycle](../lifecycle.md) and [security](../security.md). The exact help text of each command is its golden
page in [`framework/tests/golden/help/`](../../../../framework/tests/golden/help/), which a test compares with
the built program.

```mermaid
flowchart LR
  A["facade args"] --> P{parse}
  P -->|help, version, usage error| O["print; no service contacted"]
  P -->|command| C["daemon client: connect or wake the home's daemon"]
  C --> R["result to stdout; guidance and errors to stderr"]
  R --> X["exit code"]
  C -->|attach, foreground start or resume| T["terminal view until detach or CLI exit"]
  T --> X
```

The Shell parses its arguments before it opens any connection. Help, version and usage errors never start or
reach Facade Framework. A command then connects to the daemon of its Facade home (waking it when needed, as the
[daemon API](daemon-api.md) describes), prints the result and exits.

### Rules

1. **SHELL-1** The public commands are `start`, `stop`, `list`, `resume`, `rename`, `attach`, `send`, `screen`,
   `type`, `status`, `machine` (`add`, `connect`, `list`, `remove`, `rename`) and `upgrade`. Each visible command
   appears in exactly one group of the root help.
2. **SHELL-2** `facade` alone, `facade help`, `facade -h` and `facade --help` print the root page; `facade machine`
   prints the machine page; `facade <COMMAND> --help`, `-h` and `facade help <COMMAND>` print that command's page.
   Help goes to standard output with exit code 0.
3. **SHELL-3** A command that needs arguments, run without any (`start`, `attach`, `stop`, `screen`, `rename`,
   `send`, `type`, `machine add`, `machine connect`, `machine remove`, `machine rename`), prints its help on
   standard error and exits 2.
4. **SHELL-4** `facade -V` and `facade --version` print `facade <build>` and exit 0. An unknown command, retired
   commands included, or an unknown option is an error with a tip, exit code 2. None of these reach Facade
   Framework.
5. **SHELL-5** Facade Framework's options come before the CLI name in `start` and before the SSH arguments in
   `machine add` and `machine connect`. Every word after the CLI name goes to the CLI unchanged, even one that
   starts with `-`; every word from the first SSH argument on goes to `ssh`.
6. **SHELL-6** Exit codes: 0 for success, help and version; 1 for a failed command; 2 for a usage error, an
   invalid argument the service refuses, or a start without a CLI. `attach`, a foreground `start` and a foreground
   `resume` exit 0 on detach and with the CLI's own exit code when it ends, or 128 plus the signal's number.
7. **SHELL-7** Results and completion receipts go to standard output. Guidance for an empty result, diagnostics,
   warnings, progress and errors go to standard error. A failed project configuration restore can give the local
   Shell a warning with the cause and the path to a recovery copy (STORE-16). A reader that closes early, as in
   `facade list | head`, ends the command quietly with code 0. When a start or resume waits for capacity on its
   destination (START-63), Shell prints
   `Waiting to start. This machine is already starting {limit} agents.` on standard error.
8. **SHELL-8** An error prints what happened and, where there is one, the next step on its own line, with the
   service's own words for its reason.
9. **SHELL-9** `FACADE_HOME` selects the Facade home and must be absolute. Unset or empty, the installed `facade`
   uses the home it is installed in, else `.facade` in `HOME` (or `USERPROFILE`).
10. **SHELL-10** `start` and `resume` carry the Shell's environment and current folder to the daemon. Variables
    whose name or value is not UTF-8 are left out and named on standard error.
11. **SHELL-11** `start [-n NAME] [--machine MACHINE] [--workdir DIRECTORY] [--worktree BRANCH] [-d] <CLI>
    [CLI_ARGS]...` runs a built-in or configured CLI. The built-in names are `claude`, `codex`, `agy`, `muse`,
    `opencode`, `pi`, `devin`, `grok` (Grok Build), `kiro-cli`, `qoder`, `omp` (Oh My Pi) and `copilot` (GitHub
    Copilot CLI); `facade.json` can add others. In the foreground it opens the agent's terminal; with `-d` it prints
    the name and reference, and the worktree's path when one was made. Without a CLI it lists the CLIs it can start
    and exits 2. `--workdir` cannot be empty.
12. **SHELL-12** `list`, `stop` and `resume` take at most one scope. `--local` uses no SSH; `--machine MACHINE`
    asks that machine; `stop --all` stops every running managed agent on the reachable machines. Two scopes, a
    scope with agents, or a `resume` scope with a reference or `-d`, is a usage error.
13. **SHELL-13** `stop` prints `Stopping {agent}.` once the complete batch is accepted or settled. For a target
    whose exit is confirmed in the final response it prints `Stopped {agent}.`. It keeps the successful items
    in order on standard output, reports failures on standard error, and exits 1 if any target or machine fails.
    A route that supplies only the final response keeps the command waiting for that response (DAPI-21).
14. **SHELL-14** `resume` with no reference lists the resumable agents and saved sessions; `resume [-d] REFERENCE`
    resumes one. A reference is an ended agent's reference, number or name, or a session ID, alone or as
    `<CLI>:<ID>`. Right after `facade stop`, the resume waits until the CLI has exited and then resumes the agent
    (LIFE-24). When a holder of Facade Framework 0.0.4 answers that the run is still stopping, the Shell prints
    `{target} is stopping.` and the tip `Wait until the CLI exits, then try again.` and exits 1.
15. **SHELL-15** `screen [-n|--lines N] AGENT` prints the last N lines (1–2,000, default 50) of the screen and
    scrollback as text ending with a line break, for running and ended agents.
16. **SHELL-16** `type AGENT (TEXT | -k KEY)...` types text and presses keys in the given order as one input
    operation: up to 100 keys, nonempty text without control characters, at most 1 MiB in all. `--enter` after a
    single text, with no keys, is the older form of `-k Enter`.
17. **SHELL-17** `send [-w | -r] [-t SECONDS] RECIPIENT TEXT` sends one message of at most 8,000 characters and
    540 lines. It prints the receipt once the message is in the recipient's inbox; `-w` waits for delivery; `-r`
    prints the first linked reply, ending with a line break. `-t` is the whole command's budget, 1–300 seconds
    (default 30). The daemon spends the time left from receipt of the send, including admission. A wait that
    expires exits 1. If the send call reaches the local deadline without a delivery or reply receipt, the
    diagnostic names the wait and explains that the message may never have been saved, may still be queued,
    or may already have been delivered. It gives the `facade screen` command to look for the message in a
    managed agent's terminal. Confirm the outcome with the recipient before resending.
18. **SHELL-18** `status` prints four parts: state, local home, Guest MCP launcher, and the CLIs each machine can
    start. `status AGENT` shows one agent's state, folder, session and launch details. If the running
    CLI has no complete input reading, it shows the reason on the `Message input` line.
19. **SHELL-19** `machine add [--home PATH] [--bidirectional] SSH_ARGS...` connects and saves a machine, installing
    or upgrading Facade Framework there when needed; `machine connect [--home PATH] SSH_ARGS...` connects while the
    command runs and installs nothing: an older build connects as it is, and a home without Facade Framework fails
    with the `machine add` command that installs it. `--home` is the other machine's Facade home and must be an
    absolute path.
20. **SHELL-20** `machine rename MACHINE NAME` takes a name of lowercase letters, digits and hyphens. `machine
    remove [--bidirectional] MACHINE` and `machine list` complete the machine commands.
21. **SHELL-21** `upgrade [--version X.Y.Z]` takes three decimal numbers. It checks the stable release before it
    downloads anything.
22. **SHELL-22** The hidden commands `daemon`, `keeper`, `hook`, `machine link`, `machine serve` and
    `machine ssh-admin` are for Facade Framework itself. All but `machine link` print errors as
    `facade: <error>` without tips; a hook always exits 0.

### Commands

| Command | Usage | Notes |
| --- | --- | --- |
| `start` | `facade start [OPTIONS] <CLI> [CLI_ARGS]...` | `-n/--name`, `--machine`, `--workdir`, `--worktree`, `-d/--detach`; `--machine` installs or upgrades Facade Framework there when needed (DAPI-15, DAPI-44) |
| `list` | `facade list [--local \| --machine <MACHINE>]` | Running managed agents and connected Guests, newest first |
| `stop` | `facade stop <AGENT>...`, `--local`, `--machine <MACHINE>`, `--all` | Records, screens and inboxes are kept; agents it started keep running |
| `resume` | `facade resume [--local \| --machine <MACHINE>]`; `facade resume [-d] <REFERENCE>` | Lists, or resumes one; resuming onto another machine installs or upgrades Facade Framework there when needed |
| `rename` | `facade rename <AGENT> <NAME>` | Running or ended agent, or connected Guest; the reference stays |
| `attach` | `facade attach <AGENT>` | Running managed agent; Ctrl+] detaches |
| `send` | `facade send [-w \| -r] [-t <SECONDS>] <RECIPIENT> <TEXT>` | `-w/--wait-delivery`, `-r/--wait-reply`, `-t/--timeout` |
| `screen` | `facade screen [-n <N>] <AGENT>` | `-n/--lines` |
| `type` | `facade type <AGENT> (<TEXT> \| -k <KEY>)...` | `-k/--key`; keys are listed in `facade type --help` |
| `status` | `facade status [AGENT]` | Starts the local Facade Framework when it sleeps |
| `machine add` | `facade machine add [--home <PATH>] [--bidirectional] <SSH_ARGS>...` | Saves the verified SSH arguments and installs or upgrades Facade Framework there. To update an address, add the same remote Facade home with the new SSH destination. |
| `machine connect` | `facade machine connect [--home <PATH>] <SSH_ARGS>...` | Two-way connection while it runs; installs nothing |
| `machine list` | `facade machine list` | No SSH |
| `machine remove` | `facade machine remove [--bidirectional] <MACHINE>` | Logs in over the saved connection to take this machine's key back (NET-35) |
| `machine rename` | `facade machine rename <MACHINE> <NAME>` | Lowercase letters, digits, hyphens |
| `upgrade` | `facade upgrade [--version X.Y.Z]` | Hands off running services without stopping agents |

`AGENT` accepts a reference such as `a3@devbox`, a number such as `a3` (or the legacy `#a3`) or a name; a name or
number alone searches the awake reachable machines (DAPI-10, DAPI-11). `MACHINE` accepts a name or an ID from
`facade machine list`.

### Command details

#### list

The table shows the agent, state, CLI, folder, age and `Session`: the latest saved native session name, the
session preview when unnamed, or `-`. It asks the reachable machines without starting a sleeping daemon.

#### status

Without an agent: the versions and active agent count; the home, settings file and the daemon and keeper process
IDs; the Guest MCP launcher path; then, for this machine first and each saved or connected machine after it, the
CLIs installed there and not turned off by its `facade.json`. A machine it cannot reach shows why. With an agent:
the Agent State with its reason for `Waiting for you` and `Error`, the folder, `Session` (name or preview),
`Session ID` and viewers. If there are warnings, the **Launch notes** section says what Facade Framework could not
provide and which of the person's settings do not apply to this run or conflict with it.
An ended agent reads `Ended (stopped)`, `Ended (code N)`, `Ended (signal <SIGNAL>)` or `Ended`.

#### resume

The list wakes each machine it can reach and names those it could not. It has `Ended` rows for managed agents whose
run ended, however it ended, and `Saved` rows for sessions in the CLIs' own history in the current folder. Copy the `Reference` column to `facade resume <REFERENCE>` in the same folder. A
`Saved` row's reference is the first eight characters of the session ID when they match no other session the
command searches there, and the full ID otherwise. Resume waits up to 30 seconds for the previous run to let go.
A resume whose CLI program is missing on that machine fails with, for example, `Could not resume Ada (a1@devbox).
opencode was not found on PATH. Facade Framework reads PATH from …`, naming the file the login shell reads where
PATH came from it (DAPI-22).

#### send

Each invocation takes one recipient and one text. A reply to a waiting Shell request goes to its command address,
such as `c17@devbox` (DAPI-27).

#### type

Key names: Enter, Esc, Tab, Shift+Tab, Backspace, Delete, Up, Down, Left, Right, Home, End, PageUp, PageDown, Space,
Ctrl+A to Ctrl+Z, or one character. Quote text that contains spaces.

#### attach

Ctrl+] detaches and leaves the agent running. Without a console the command explains how to read the screen
instead.

#### machine add

If a saved machine's address changes, run `facade machine add` again with the new address. If you used `--home`
the first time, use it again. Facade Framework confirms the machine ID before updating the saved connection
(NET-6, NET-33). A saved SSH login failure names the machine and its saved SSH address, describes the failure,
and gives repair guidance where it applies (NET-15).

#### machine connect

The connection lasts while the command runs (Ctrl+C disconnects) and keeps the daemons at both ends running. It
uses the build the other machine has; a newer one is refused. Where that home has no Facade Framework, it fails
with `Facade Framework is not installed on staging. 'facade machine connect' can only start an existing
installation.` and the tip `Please install it with 'facade machine add --home /srv/facade staging'.` (DAPI-37)

### Exit codes

| Code | When | Implementation |
| --- | --- | --- |
| 0 | Success, help, version, detach, or a reader that closed standard output | `framework/crates/facade/src/main.rs` `main`; `framework/crates/facade/src/output.rs` `write_or_end` |
| 1 | A failed command, a stop or send that partly failed, an expired reply wait, an agent removed or unreachable while attached | `framework/crates/facade/src/errors.rs` `exit_code` |
| 2 | A usage error, a command run without its arguments, a service `invalid_argument`, a start without a CLI | `framework/crates/facade/src/arguments.rs` `ParseError`; `framework/crates/facade/src/errors.rs` `Problem::exit_code` |
| CLI's code | The attached CLI exited (attach, foreground start or resume) | `framework/crates/facade/src/attach/mod.rs` `AttachEnd::code` |
| 128 + N | The attached CLI ended by signal N, or the Shell itself was ended by signal N while attached | `framework/crates/facade/src/attach/mod.rs` `exit_code`, `follow_signals` |
| 3 | Hidden `machine serve --no-start` found the daemon asleep | `framework/crates/facade/src/machine/connection.rs` `serve_stdio` |

### Environment variables

| Variable | Read or set by | Meaning |
| --- | --- | --- |
| `FACADE_HOME` | Shell, relay, services | The Facade home, an absolute path. Unset or empty: the installation's home, else `~/.facade`. A relative value is an error. |
| `HOME`, `USERPROFILE` | Shell, relay | Where the default `.facade` is, when no installation home applies |
| `FACADE_AGENT` | Set by Facade Framework in a managed run; read by `facade hook` | The run's agent ID |
| `FACADE_RUN` | Set by Facade Framework in a managed Kiro run; read by `facade hook` | The path of the run's folder (START-36) |
| `FACADE_RUN_TOKEN` | Set by Facade Framework in a managed run | The run relay's private credential; never carried to another start |
| `FACADE_STARTUP_SELECT_HOME`, `FACADE_STARTUP_REPORT`, `FACADE_EDITOR_STARTUP_REPORT`, `FACADE_UPGRADE_REPORT` | Facade Framework's own launchers | Internal handshakes between the relay, editor, upgrade and `facade daemon`; not for people |
| `FACADE_TEST_*` | Test builds | Test hooks; a release build does not offer them |

### Scenarios

- You run `facade start -d -n Nova codex --model gpt-6.2-sol`. The Shell sends `codex --model gpt-6.2-sol` with your
  folder and environment. You see `Nova` and its reference, and the code is 0.
- You run `facade stop a1 missing`. a1 stops; `missing` is not found. You see a1's receipt on standard output, the
  error on standard error, and the code is 1.
- You run `facade send`. You see the send help on standard error, and the code is 2.
- You run `facade list | head -1`. You see one line, and the code is 0.
- You run `facade attach Nova`, and Nova's CLI exits with 3. You return to your shell page, see one receipt, and the
  code is 3.

### Why it works this way

- Parsing never opens a socket, so help and usage errors are instant and cannot wake machines.
- Words after the CLI name belong to the CLI, so a CLI's own `-m` or `--help` reaches it.
- Separate streams keep receipts scriptable while guidance and errors stay visible.

### Not done

- No shell completion command, no `ls`, `rm`, `remove`, `inspect` or `version` command; these are unknown commands.
- No machine-readable output format.
- No per-command configuration file: settings come from `facade.json` ([settings](settings.md)).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| SHELL-1 | THE Shell MUST offer the public commands start, stop, list, resume, rename, attach, send, screen, type, status, machine (add, connect, list, remove, rename) and upgrade, each in one root help group. | `framework/crates/facade/src/arguments.rs` `Command`, `MachineAction`; `framework/crates/facade/src/help.rs` | `framework/crates/facade/src/help.rs` `every_visible_root_command_is_in_exactly_one_group`; `framework/tests/tests/commands.rs` `shell_1_the_root_page_groups_the_commands` | implemented |
| SHELL-2 | WHEN help is asked in any supported form, THE Shell MUST print the one matching page to standard output and exit 0. | `framework/crates/facade/src/arguments.rs` `parse_from`, `requested_help` | `framework/tests/tests/commands.rs` `shell_2_3_every_help_page_is_its_golden_file_whichever_way_it_is_asked_for`; `framework/crates/facade/src/help.rs` `every_way_of_asking_prints_one_page` | implemented |
| SHELL-3 | WHEN a command that needs arguments runs without any, THE Shell MUST print its help to standard error and exit 2. | `framework/crates/facade/src/arguments.rs` `usage_help`; `framework/crates/facade/src/main.rs` `main` | `framework/tests/tests/commands.rs` `shell_2_3_every_help_page_is_its_golden_file_whichever_way_it_is_asked_for` | implemented |
| SHELL-4 | WHEN the version is asked, THE Shell MUST print `facade <build>` and exit 0; IF a command or option is unknown, THEN THE Shell MUST print an error with a tip and exit 2; THE Shell MUST NOT reach Facade Framework in either case. | `framework/crates/facade/src/arguments.rs` `unknown_command`; `framework/crates/facade/src/main.rs` `run` | `framework/tests/tests/cli.rs` `version_flags_and_retired_commands_reach_no_facade`, `an_unknown_option_before_the_program_exits_2_without_reaching_facade` | implemented |
| SHELL-5 | THE Shell MUST pass every word after the CLI name to the CLI unchanged and MUST NOT pass a Facade Framework option placed after the SSH arguments to `ssh`. | `framework/crates/facade/src/arguments.rs` `StartOptions`, `SshTarget` | `framework/tests/tests/commands.rs` `start_takes_its_options_before_the_cli_and_forwards_every_word_after_it`; `framework/tests/tests/cli.rs` `every_word_after_the_program_is_the_program_s`, `misplaced_machine_add_options_never_reach_ssh` | implemented |
| SHELL-6 | WHEN a command ends, THE Shell MUST exit 0 on success, 1 on failure and 2 on a usage error or `invalid_argument`; WHEN an attached CLI ends, THE Shell MUST exit with its code, or 128 plus its signal number. | `framework/crates/facade/src/errors.rs` `exit_code`; `framework/crates/facade/src/attach/mod.rs` `AttachEnd::code` | `framework/tests/tests/commands.rs` `interactive_start_propagates_process_exit_status` | implemented |
| SHELL-7 | THE Shell MUST write results and receipts to standard output and guidance, diagnostics, progress and errors to standard error. IF the local Terminal hello includes project restore warnings, THEN THE Shell MUST write the warnings to standard error. IF standard output closes early, THEN THE Shell MUST end with code 0. | `framework/crates/facade/src/output.rs` `write_or_end`; `framework/crates/facade/src/daemon_client.rs` `shell_connection` | `framework/tests/tests/commands.rs` `a_command_whose_reader_closes_early_ends_quietly`; `framework/tests/tests/providers.rs` `project_configuration_is_kept_until_startup_can_restore_it` | implemented |
| SHELL-8 | WHEN a command fails, THE Shell MUST print the cause in the service's words and the next step where one exists. | `framework/crates/facade/src/errors.rs` `report`, `cause` | `framework/crates/facade/src/errors.rs` `each_catalog_row_prints_its_error_and_tip` | implemented |
| SHELL-9 | IF `FACADE_HOME` is relative, THEN THE Shell MUST refuse it; WHEN it is unset or empty, THE installed Shell MUST use its installation's home. | `framework/crates/base/src/platform/paths/mod.rs` `home_from`; `framework/crates/facade/src/main.rs` `main` | `framework/tests/tests/guests.rs` `the_installed_shell_and_relay_select_their_own_facade_home`; `framework/tests/tests/configuration.rs` `facade_home_selects_only_its_own_settings_and_agents` | implemented |
| SHELL-10 | WHEN `start` or `resume` runs, THE Shell MUST carry its UTF-8 environment and folder, and MUST name the variables it left out. | `framework/crates/facade/src/commands.rs` `environment` | `framework/tests/tests/commands.rs` `start_reports_non_utf8_environment_variables` | implemented |
| SHELL-11 | WHEN `start -d` succeeds, THE Shell MUST print the agent's name and reference; IF no CLI is given, THEN THE Shell MUST list the CLIs it can start and exit 2; IF `--workdir` is empty, THEN THE Shell MUST refuse it. | `framework/crates/facade/src/commands.rs`; `framework/crates/facade/src/errors.rs` `Problem::MissingCli` | `framework/tests/tests/cli.rs` `detached_start_names_the_running_agent`, `start_refuses_old_options_and_an_empty_workdir`; `framework/crates/facade/src/errors.rs` `a_start_without_a_cli_says_why_a_machine_s_clis_could_not_be_listed` | implemented |
| SHELL-12 | IF `list`, `stop` or `resume` gets two scopes, a scope with agents, or a resume scope with a reference or `-d`, THEN THE Shell MUST exit 2 without starting Facade Framework. | `framework/crates/facade/src/arguments.rs` `validate` | `framework/tests/tests/cli.rs` `conflicting_list_resume_and_stop_scopes_are_usage_errors_without_starting_facade` | implemented |
| SHELL-13 | WHEN `stop` receives all target receipts, THE Shell MUST print each accepted or confirmed-ended target; IF any failed, THEN THE Shell MUST report the failures and exit 1. | `framework/crates/facade/src/commands.rs` `stop`, `report_stop`; `framework/crates/base/src/protocol/api_v1/daemon_client.rs` `call_stop` | `framework/tests/tests/cli.rs` `stop_keeps_successful_receipts_when_other_targets_fail_and_scopes_skip_guests`, `stop_confirms_each_explicit_target_once` | implemented |
| SHELL-14 | WHEN `resume` gets a reference, THE Shell MUST resume that ended agent or saved session, accepting a session ID alone or as `<CLI>:<ID>`. IF a holder of Facade Framework 0.0.4 answers that the run it resumes is stopping, THE Shell MUST print the stopping diagnostic and exit 1. | `framework/crates/facade/src/commands.rs`; `framework/crates/facade/src/errors.rs`; `framework/crates/daemon/src/control/resume.rs` `resume_agent` | `framework/tests/tests/resume.rs` `dapi_22_life_23_25_shell_14_start_48_53_resume_lists_a_stopped_agent_and_reuses_its_launch_choices`, `dapi_13_life_4_23_24_shell_14_a_resume_right_after_a_stop_waits_for_it_and_resumes`; `framework/crates/facade/src/errors.rs` `shell_14_pending_stop_requires_a_resolved_number`; `framework/crates/facade/src/output.rs` `a_narrow_resume_table_fits_wide_session_names_and_keeps_the_full_session_ref` | implemented |
| SHELL-15 | IF `screen -n` is outside 1–2,000, THEN THE Shell MUST refuse it; THE Shell MUST end the printed text with a line break. | `framework/crates/facade/src/arguments.rs` `Command::Screen` | `framework/tests/tests/commands.rs` `commands_start_list_read_and_stop_agents` | implemented |
| SHELL-16 | WHEN `type` gets text and keys, THE Shell MUST send them in the given order as one input; IF text is empty or holds a control character, a key is unknown or more than 100 keys are given, or the input exceeds 1 MiB, THEN THE Shell MUST exit 2. | `framework/crates/facade/src/arguments.rs` `TypeOperands::validate`, `validate_type_text`, `validate_type_keys` | `framework/tests/tests/input.rs` `type_pastes_text_and_presses_keys`, `shell_type_writes_exact_paste_and_enter_bytes_to_its_target`, `public_keys_have_a_limit_and_api_v1_keeps_its_existing_keys` | implemented |
| SHELL-17 | IF `send` combines `-w` and `-r`, has a timeout outside 1–300 or a text over 8,000 characters or 540 lines, THEN THE Shell MUST exit 2; WHEN a wait expires, THE Shell MUST report the known outcome and exit 1. IF the send call reaches the Shell deadline without a delivery or reply receipt, THE Shell MUST identify the wait, explain that delivery is unknown and give the screen command to check a managed recipient. | `framework/crates/facade/src/arguments.rs` `SendOperands::validate`, `send_timeout`, `validate_message`; `framework/crates/facade/src/errors.rs` `send_failed` | `framework/tests/tests/messages.rs` `dapi_23_msg_2_shell_17_shell_send_saves_behind_a_draft_and_waits_for_delivery_when_requested`; `framework/crates/facade/src/errors.rs` `a_reply_timeout_names_the_message_by_its_machine`, `a_local_send_timeout_reports_an_unknown_outcome` | implemented |
| SHELL-18 | WHEN `status` runs without an agent, THE Shell MUST start the local Facade Framework if it sleeps and print the state, home, Guest MCP launcher and each machine's CLIs. WHEN `status AGENT` shows a running agent whose input state is unknown, THE Shell MUST show the input reader's finding. | `framework/crates/facade/src/commands.rs` `inspect_text()`; `framework/crates/daemon/src/access/calls.rs` `status_request` | `framework/crates/facade/src/commands.rs` `status_shows_settings_services_and_each_machine_s_clis`; `framework/tests/tests/cli.rs` `status_on_an_empty_home_starts_the_service`; `framework/crates/facade/src/commands.rs` `inspect_shows_the_agents_process_and_launch_facts` | implemented |
| SHELL-19 | IF `--home` of `machine add` or `machine connect` is not absolute, THEN THE Shell MUST refuse it before running SSH; WHEN `machine connect` finds no Facade Framework in that home, THE Shell MUST install nothing and fail naming the `machine add` command. | `framework/crates/facade/src/arguments.rs` `remote_home`; `framework/crates/facade/src/machine/login.rs` `bootstrap_ssh`, `machine_command_tip` | `framework/tests/tests/cli.rs` `misplaced_machine_add_options_never_reach_ssh`; `framework/tests/tests/machines_versions.rs` `dapi_15_37_net_34_ovr_7_shell_19_a_foreground_connection_installs_nothing` | implemented |
| SHELL-20 | IF a new machine name holds anything but lowercase letters, digits and hyphens, THEN THE Shell MUST refuse it before contacting Facade Framework, and THE daemon MUST refuse it too. | `framework/crates/facade/src/arguments.rs` `validate`; `framework/crates/base/src/protocol/address/mod.rs` `is_machine_name`; `framework/crates/daemon/src/network/machines.rs` `rename_local_machine` | none | implemented |
| SHELL-21 | IF `upgrade --version` is not three decimal numbers, THEN THE Shell MUST exit 2 before any download. | `framework/crates/facade/src/arguments.rs` `upgrade_version` | `framework/tests/tests/install.rs` `shell_21_a_fixed_upgrade_to_a_missing_version_says_so_once` | implemented |
| SHELL-22 | WHEN `daemon`, `keeper`, `hook`, `machine serve` or `machine ssh-admin` fails, THE Shell MUST print `facade: <error>`; WHEN a hook runs, THE Shell MUST exit 0 and MUST NOT start Facade Framework. | `framework/crates/facade/src/main.rs` `main`; `framework/crates/facade/src/hooks.rs` `run` | `framework/tests/tests/hooks.rs` `shell_22_hooks_never_start_facade_and_always_exit_0` | implemented |

### Invariants

- Help, version and usage errors open no connection.
- The golden help pages and the built program agree byte for byte.
- A partial failure never hides the receipts of the targets that succeeded.

### Change guide

- Commands and options: `framework/crates/facade/src/arguments.rs`; help pages: `framework/crates/facade/src/help.rs`;
  output: `framework/crates/facade/src/output.rs` and `commands.rs`; errors: `errors.rs`.
- A help change needs the golden pages regenerated:
  `FACADE_REGENERATE=1 cargo test -p facade-scenarios --test commands`.
- Run `cargo test -p facade` and `cargo test -p facade-scenarios --test cli --test commands`.
- Update this file and, for behavior, the spec that owns it.

### Pitfalls

- A Shell that parsed after connecting would wake machines for `--help`; keep parsing first (SHELL-4).
- Options placed after the CLI name belong to the CLI; a fix that "helps" by reading them breaks CLI flags such as
  `-m` (SHELL-5).

### Inconsistencies and open questions

- SHELL-20 has no test of the machine name rule. Option: a unit test beside the rename command.
- `facade type --enter` works but is not on the help page. Effect: people only learn `-k Enter`. Options: keep it as
  an undocumented older form, or list it.
