# Shell

This page defines the `facade` commands, exit codes, output streams and environment variables. For what the commands do,
see [startup](../startup.md), [messaging](../messaging.md), [terminals](../terminals.md), [network](../network.md),
[lifecycle](../lifecycle.md) and [security](../security.md).

Read this page before you change a command, an option, an exit code or the output stream a command uses. A test compares
the built program's help output with the files in
[`framework/tests/golden/help/`](../../../../framework/tests/golden/help/).

## Rules

| ID | Rule | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| SHELL-1 | THE Shell MUST offer the public commands start, stop, list, resume, rename, attach, send, screen, type, status, machine (add, connect, list, remove, rename) and upgrade, each in one root help group. | `framework/crates/facade/src/arguments.rs` `Command`, `MachineAction`; `framework/crates/facade/src/help.rs` | `framework/crates/facade/src/help.rs` `every_visible_root_command_is_in_exactly_one_group`; `framework/tests/tests/commands.rs` `shell_1_the_root_page_groups_the_commands` | implemented |
| SHELL-2 | WHEN help is asked in any supported form, THE Shell MUST print the one matching page to standard output and exit 0. | `framework/crates/facade/src/arguments.rs` `parse_from`, `requested_help` | `framework/tests/tests/commands.rs` `shell_2_3_every_help_page_is_its_golden_file_whichever_way_it_is_asked_for`; `framework/crates/facade/src/help.rs` `every_way_of_asking_prints_one_page` | implemented |
| SHELL-3 | WHEN a command that needs arguments runs without any, THE Shell MUST print its help to standard error and exit 2. | `framework/crates/facade/src/arguments.rs` `usage_help`; `framework/crates/facade/src/main.rs` `main` | `framework/tests/tests/commands.rs` `shell_2_3_every_help_page_is_its_golden_file_whichever_way_it_is_asked_for` | implemented |
| SHELL-4 | WHEN the version is asked, THE Shell MUST print `facade <build>` and exit 0; IF a command or option is unknown, THEN THE Shell MUST print an error with a tip and exit 2; THE Shell MUST NOT reach Facade Framework in either case. | `framework/crates/facade/src/arguments.rs` `unknown_command`; `framework/crates/facade/src/main.rs` `run` | `framework/tests/tests/cli.rs` `version_flags_and_retired_commands_reach_no_facade`, `an_unknown_option_before_the_program_exits_2_without_reaching_facade` | implemented |
| SHELL-5 | THE Shell MUST pass every word after the CLI name to the CLI unchanged and MUST NOT pass a Facade Framework option placed after the SSH arguments to `ssh`. | `framework/crates/facade/src/arguments.rs` `StartOptions`, `SshTarget` | `framework/tests/tests/commands.rs` `start_takes_its_options_before_the_cli_and_forwards_every_word_after_it`; `framework/tests/tests/cli.rs` `every_word_after_the_program_is_the_program_s`, `misplaced_machine_add_options_never_reach_ssh` | implemented |
| SHELL-6 | WHEN a command ends, THE Shell MUST exit 0 on success, 1 on failure and 2 on a usage error or `invalid_argument`; WHEN an attached CLI ends, THE Shell MUST exit with its code, or 128 plus its signal number. | `framework/crates/facade/src/errors.rs` `exit_code`; `framework/crates/facade/src/attach/mod.rs` `AttachEnd::code` | `framework/tests/tests/commands.rs` `interactive_start_propagates_process_exit_status` | implemented |
| SHELL-7 | THE Shell MUST write results and receipts to standard output and guidance, diagnostics, progress and errors to standard error. IF standard output closes early, THEN THE Shell MUST end with code 0. | `framework/crates/facade/src/output.rs` `write_or_end` | `framework/tests/tests/commands.rs` `a_command_whose_reader_closes_early_ends_quietly` | implemented |
| SHELL-8 | WHEN a command fails, THE Shell MUST print the cause in the service's words and the next step where one exists. | `framework/crates/facade/src/errors.rs` `report`, `cause` | `framework/crates/facade/src/errors.rs` `each_catalog_row_prints_its_error_and_tip` | implemented |
| SHELL-9 | IF `FACADE_HOME` is relative, THEN THE Shell MUST refuse it; WHEN it is unset or empty, THE installed Shell MUST use its installation's home. | `framework/crates/base/src/platform/paths/mod.rs` `home_from`; `framework/crates/facade/src/main.rs` `main` | `framework/tests/tests/guests.rs` `the_installed_shell_and_relay_select_their_own_facade_home`; `framework/tests/tests/configuration.rs` `facade_home_selects_only_its_own_settings_and_agents` | implemented |
| SHELL-10 | WHEN `start` or `resume` runs, THE Shell MUST carry its UTF-8 environment and folder, and MUST name the variables it left out. | `framework/crates/facade/src/commands.rs` `environment` | `framework/tests/tests/commands.rs` `start_reports_non_utf8_environment_variables` | implemented |
| SHELL-11 | WHEN `start -d` succeeds, THE Shell MUST print the agent's name and reference; IF no CLI is given, THEN THE Shell MUST list the CLIs it can start and exit 2; IF `--workdir` is empty, THEN THE Shell MUST refuse it. | `framework/crates/facade/src/commands.rs`; `framework/crates/facade/src/errors.rs` `Problem::MissingCli` | `framework/tests/tests/cli.rs` `detached_start_names_the_running_agent`, `start_refuses_old_options_and_an_empty_workdir`; `framework/crates/facade/src/errors.rs` `a_start_without_a_cli_says_why_a_machine_s_clis_could_not_be_listed` | implemented |
| SHELL-12 | IF `list`, `stop` or `resume` gets two scopes, a scope with agents, or a resume scope with a reference or `-d`, THEN THE Shell MUST exit 2 without starting Facade Framework. | `framework/crates/facade/src/arguments.rs` `validate` | `framework/tests/tests/cli.rs` `conflicting_list_resume_and_stop_scopes_are_usage_errors_without_starting_facade` | implemented |
| SHELL-13 | WHEN `stop` receives all target receipts, THE Shell MUST print each accepted target; IF any failed, THEN THE Shell MUST report the failures and exit 1. | `framework/crates/facade/src/commands.rs` `stop`, `report_stop`; `framework/crates/base/src/protocol/api_v1/daemon_client.rs` `call_stop` | `framework/tests/tests/cli.rs` `stop_keeps_successful_receipts_when_other_targets_fail_and_scopes_skip_guests`, `stop_confirms_each_explicit_target_once` | implemented |
| SHELL-14 | WHEN `resume` gets a reference, THE Shell MUST resume that ended agent or saved session, accepting a session ID alone or as `<CLI>:<ID>`. | `framework/crates/facade/src/commands.rs`; `framework/crates/facade/src/errors.rs`; `framework/crates/daemon/src/control/resume.rs` `resume_agent` | `framework/tests/tests/resume.rs` `dapi_22_life_23_25_shell_14_start_48_53_resume_lists_a_stopped_agent_and_reuses_its_launch_choices`, `dapi_13_life_4_23_24_shell_14_a_resume_right_after_a_stop_waits_for_it_and_resumes`; `framework/crates/facade/src/output.rs` `a_narrow_resume_table_fits_wide_session_names_and_keeps_the_full_session_ref` | implemented |
| SHELL-15 | IF `screen -n` is outside 1–2,000, THEN THE Shell MUST refuse it; THE Shell MUST end the printed text with a line break. | `framework/crates/facade/src/arguments.rs` `Command::Screen` | `framework/tests/tests/commands.rs` `commands_start_list_read_and_stop_agents` | implemented |
| SHELL-16 | WHEN `type` gets text and keys, THE Shell MUST send them in the given order as one input; IF text is empty or holds a control character, a key is unknown or more than 100 keys are given, or the input exceeds 1 MiB, THEN THE Shell MUST exit 2. | `framework/crates/facade/src/arguments.rs` `TypeOperands::validate`, `validate_type_text`, `validate_type_keys` | `framework/tests/tests/input.rs` `type_pastes_text_and_presses_keys`, `shell_type_writes_exact_paste_and_enter_bytes_to_its_target`, `public_keys_have_a_limit_and_api_v1_keeps_its_existing_keys` | implemented |
| SHELL-17 | IF `send` combines `-w` and `-r`, has a timeout outside 1–300 or a text over 8,000 characters or 540 lines, THEN THE Shell MUST exit 2; WHEN a wait expires, THE Shell MUST report the known outcome and exit 1. IF the send call reaches the Shell deadline without a delivery or reply receipt, THE Shell MUST identify the wait, explain that delivery is unknown and give the screen command to check a managed recipient. | `framework/crates/facade/src/arguments.rs` `SendOperands::validate`, `send_timeout`, `validate_message`; `framework/crates/facade/src/errors.rs` `send_failed` | `framework/tests/tests/messages.rs` `dapi_23_msg_2_shell_17_shell_send_saves_behind_a_draft_and_waits_for_delivery_when_requested`; `framework/crates/facade/src/errors.rs` `a_reply_timeout_names_the_message_by_its_machine`, `a_local_send_timeout_reports_an_unknown_outcome` | implemented |
| SHELL-18 | WHEN `status` runs without an agent, THE Shell MUST start the local Facade Framework if it sleeps and print the state, home, Guest MCP launcher and each machine's CLIs. WHEN `status AGENT` shows a running agent whose input state is unknown, THE Shell MUST show the input reader's finding. | `framework/crates/facade/src/commands.rs` `inspect_text()`; `framework/crates/daemon/src/access/calls.rs` `status_request` | `framework/crates/facade/src/commands.rs` `status_shows_settings_services_and_each_machine_s_clis`; `framework/tests/tests/cli.rs` `status_on_an_empty_home_starts_the_service`; `framework/crates/facade/src/commands.rs` `inspect_shows_the_agents_process_and_launch_facts` | implemented |
| SHELL-19 | IF `--home` of `machine add` or `machine connect` is not absolute, THEN THE Shell MUST refuse it before running SSH; WHEN `machine connect` finds no Facade Framework in that home, THE Shell MUST install nothing and fail naming the `machine add` command. | `framework/crates/facade/src/arguments.rs` `remote_home`; `framework/crates/facade/src/machine/login.rs` `bootstrap_ssh`, `machine_command_tip` | `framework/tests/tests/cli.rs` `misplaced_machine_add_options_never_reach_ssh`; `framework/tests/tests/machines_versions.rs` `dapi_15_37_net_34_ovr_7_shell_19_a_foreground_connection_installs_nothing` | implemented |
| SHELL-20 | IF a new machine name holds anything but lowercase letters, digits and hyphens, THEN THE Shell MUST refuse it before contacting Facade Framework, and THE daemon MUST refuse it too. | `framework/crates/facade/src/arguments.rs` `validate`; `framework/crates/base/src/protocol/address/mod.rs` `is_machine_name`; `framework/crates/daemon/src/network/machines.rs` `rename_local_machine` | none | implemented |
| SHELL-21 | IF `upgrade --version` is not three decimal numbers, THEN THE Shell MUST exit 2 before any download. | `framework/crates/facade/src/arguments.rs` `upgrade_version` | `framework/tests/tests/install.rs` `shell_21_a_fixed_upgrade_to_a_missing_version_says_so_once` | implemented |
| SHELL-22 | WHEN `daemon`, `keeper`, `hook`, `machine serve` or `machine ssh-admin` fails, THE Shell MUST print `facade: <error>`; WHEN a hook runs, THE Shell MUST exit 0 and MUST NOT start Facade Framework. | `framework/crates/facade/src/main.rs` `main`; `framework/crates/facade/src/hooks.rs` `run` | `framework/tests/tests/hooks.rs` `shell_22_hooks_never_start_facade_and_always_exit_0` | implemented |

### Details

Facts the rules above do not state:

- **SHELL-2** The Shell parses its arguments before it opens any connection, so help and usage errors never wake a
  machine.
- **SHELL-5** Even an option such as `-m` goes to the CLI if it follows the CLI name.
- **SHELL-6** The Shell also exits with code 1 if a stop or send fails in part or if the attached agent is removed or
  becomes unreachable. If a signal ends Attach, the Shell exits with 128 plus the signal number. The hidden command
  `machine serve --no-start` exits with code 3 if the daemon is not running.
- **SHELL-11** If `start -d` creates a worktree, it also prints the worktree's path.
- **SHELL-13** If a route supplies only the final response, `stop` waits for that response (DAPI-21).
- **SHELL-16** With one text argument and no keys, `type` still accepts `--enter` after the text as an alias for
  `-k Enter`. The help omits this older form.
- **SHELL-17** The `send -t` timeout covers the entire command. If delivery is unknown, the message may be unsaved,
  queued or already delivered. Check with the recipient before sending it again.
- **SHELL-20** A machine name must also start with a letter or digit.
- **SHELL-22** The hidden command `machine link` reports errors the same way as public commands.

## Output

- **`list`** shows running managed agents and connected Guests, newest first. Its `Session` column has the session's
  saved native name, a preview of an unnamed session, or `-`.
- **`status`** without an agent shows versions, the active agent count, the Facade home and settings file, the daemon
  and keeper process IDs and the Guest launcher. It lists local CLIs first, then each remote machine's CLIs or the
  reason that machine did not answer. For an agent, **Launch notes** report anything Facade Framework could not provide
  and any settings that do not apply to the run or conflict with it.
- **`resume`** without a reference shows `Ended` rows for managed agents and `Saved` rows for sessions in CLI history
  for the current folder. A `Saved` row uses the first eight characters of the session ID if they form a unique, valid
  reference that needs no normalization. Otherwise it uses the full ID.

## Environment variables

| Variable | Read or set by | Meaning |
| --- | --- | --- |
| `FACADE_HOME` | Shell, relay, services | Absolute path to the Facade home. If unset or empty, use the installation's home if available, otherwise `~/.facade`. A relative path is an error. |
| `HOME`, `USERPROFILE` | Shell, relay | The home folder that holds the default `.facade` when no installation home applies |
| `FACADE_AGENT` | Set for managed runs. Among Shell commands, only `facade hook` reads it. | Agent ID for the run |
| `FACADE_RUN` | Set by Facade Framework in a managed Kiro run; read by `facade hook` | The path of the run's folder (START-36) |
| `FACADE_RUN_TOKEN` | Set for runs that need it | Private credential for the run's relay. A new run never inherits it. |
| `FACADE_STARTUP_SELECT_HOME`, `FACADE_STARTUP_REPORT`, `FACADE_EDITOR_STARTUP_REPORT`, `FACADE_UPGRADE_REPORT` | Facade Framework's own launchers | Internal handshakes between the relay, editor, upgrade and `facade daemon`; not for people |
| `FACADE_TEST_*` | Builds with debug assertions | Test hooks |

## Not done

- No shell completion command, no `ls`, `rm`, `remove`, `inspect` or `version` command; these are unknown commands.
- No machine-readable output format.
- No per-command configuration file: settings come from `facade.json` ([settings](settings.md)).

## Change guide

- After a change to the help, regenerate the golden pages from `framework/` with
  `FACADE_REGENERATE=1 cargo test --locked -p facade-scenarios --test commands`.
- Run the `facade` unit tests and the `cli` and `commands` scenarios.
