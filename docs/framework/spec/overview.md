# Overview

Facade Framework runs coding CLIs such as Claude Code and Codex as agents across your machines. It keeps a terminal open
for each CLI, reads its screen and types into it. It delivers messages between agents and provides tools to the CLIs
through MCP. This page states the principles behind that behavior and who is responsible for what.

Read this page before you change one of these principles or decide whether a task belongs to Facade Framework, the CLI,
Facade Extension or a person. The [index](../README.md) links to the rules for each area.

## Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| OVR-1 | THE MCP entry point MUST let an agent read another agent's screen (`read_screen`), type text in its terminal (`type_text`) and press keys there (`press_keys`). | `framework/crates/base/src/texts/tools.json`; `framework/crates/daemon/src/access/mcp/mod.rs` `TOOLS` | `framework/tests/tests/mcp.rs` `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records`, `sec_28_each_tool_responds_through_a_relay_connection_as_its_golden_file_records` | implemented |
| OVR-2 | WHEN background work fails after a call returned, THE daemon MUST send the calling agent one 🔔 notice that says what happened and how to continue, AND MUST NOT notify on success. | `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::send`; `framework/crates/daemon/src/bus/notices.rs` | `framework/tests/tests/notices.rs` `an_inbox_send_failure_reaches_the_managed_senders_inbox` | implemented |
| OVR-3 | WHEN an agent with a creator waits for permission, an answer or a sign-in, is in Error or ends, THE daemon MUST notify its creator once per incident, as specified in LIFE-31. | `framework/crates/daemon/src/bus/notices.rs` `Bus::report_incident`, `Bus::creator_end_notice` | `framework/tests/tests/notices.rs` `a_startup_permission_wait_and_prompt_failure_share_the_reserved_notice`, `a_creator_stop_is_silent_and_another_agents_stop_reports_the_end_once` | implemented |
| OVR-4 | WHERE YOLO is on, THE daemon MUST bypass the CLI's native work approvals where the CLI supports it. WHERE YOLO is on and the launch is unattended, THE daemon MUST handle supported native startup questions. | `framework/crates/kernel/src/interface/launch.rs` `YoloRule` | `framework/tests/tests/yolo.rs` `each_launch_reads_yolo_from_the_settings_file_and_keeps_it_for_its_run`, `an_agent_start_answers_claude_s_trust_question_once_when_the_target_home_permits_it`, `an_agent_start_keeps_codex_s_model_when_the_target_home_permits_it`; `framework/tests/tests/yolo/launch.rs` `mcp_starts_apply_updater_policy_in_both_yolo_modes_and_gate_startup` | implemented |
| OVR-5 | WHEN MCP `start_agent`, Shell `start -d` or `resume -d` starts an agent, THE daemon MUST run it unattended. WHEN YOLO is off for the run, THE daemon MUST let the CLI handle updates, whoever starts it. WHEN the Shell starts an agent in the foreground or VS Code starts an agent, THE daemon MUST leave native startup questions for the person to answer and let the CLI handle updates. | `framework/crates/daemon/src/control/launch/mod.rs` `shell_unattended` | `framework/tests/tests/yolo/launch.rs` `attended_shell_starts_leave_trust_and_updates_to_the_person`, `detached_shell_starts_apply_unattended_policy_and_keep_their_source`, `mcp_starts_apply_updater_policy_in_both_yolo_modes_and_gate_startup`, `shell_resumes_use_their_own_policy_and_keep_the_creator`; `framework/tests/tests/yolo.rs` `shell_and_ide_starts_leave_claude_trust_to_the_person_with_yolo_on`; `framework/crates/drivers/tests/launch.rs` `yolo_off_unattended_and_attended_launches_are_the_same_word_for_word` | implemented |
| OVR-6 | THE Shell and relay MUST select their installation's Facade home by default, and `FACADE_HOME` WHEN set. | `framework/crates/base/src/platform/paths/mod.rs` `facade_home` | `framework/tests/tests/guests.rs` `the_installed_shell_and_relay_select_their_own_facade_home`; `framework/tests/tests/configuration.rs` `facade_home_selects_only_its_own_settings_and_agents` | implemented |
| OVR-7 | WHEN two builds meet, THE newer by numeric version and then commit time MUST be kept, AND a machine MUST change build only by the person's installer, `facade upgrade` or Facade Extension there, or by another machine's `machine add`, start or resume over a direct connection (NET-9, NET-45). | `framework/crates/base/src/platform/build.rs` `compare`, `takes_over`; `framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_action` | `framework/tests/tests/machines_add.rs` `net_12_ovr_7_ssh_refuses_a_newer_remote_home_before_serving`, `framework/tests/tests/machines_versions.rs` `life_6_net_29_ovr_7_operations_on_an_older_machine_s_agent_do_not_upgrade_it`, `dapi_36_net_9_10_ovr_7_a_start_through_another_machine_installs_nothing_behind_it`, `net_9_11_29_42_ovr_7_a_query_that_names_a_machine_installs_nothing`, `net_34_ovr_7_a_foreground_connection_installs_nothing`, `net_9_48_ovr_7_a_start_upgrades_an_older_machine_it_is_already_connected_to`, `net_49_ovr_7_a_start_whose_upgrade_fails_says_why_and_the_open_session_still_serves`, `net_13_50_ovr_7_a_start_behind_a_query_s_connection_still_upgrades_the_older_machine` | implemented |
| OVR-8 | THE default time limits for stopping an agent (LIFE-12), sending a message (MSG-18) and Shell `send --timeout` MUST each be 30 seconds. THE default delay before notifying a creator that an agent it started is waiting or in Error MUST also be 30 seconds (LIFE-31). | `framework/crates/kernel/src/runtime/mod.rs` `STOP_TIMEOUT`; `framework/crates/daemon/src/records/time_limits.rs` `SEND_TIMEOUT`; `framework/crates/daemon/src/bus/notices.rs` `WAIT_REPORT_DELAY`; `framework/crates/facade/src/arguments.rs` | `framework/tests/tests/states.rs` `a_child_waiting_for_30_seconds_is_reported_once_with_actions`; `framework/tests/tests/messages.rs` `a_message_to_a_cli_that_reads_no_input_fails_within_30_seconds_and_is_never_submitted`; `framework/crates/daemon/src/bus/messages/mod.rs` `a_delivery_s_deadline_is_what_is_left_of_its_send_at_most_29_5_seconds` | implemented |

### Details

Facts the rules above do not state:

- **OVR-1** An agent can answer a prompt in another agent's terminal without involving a person.
- **OVR-2** An explicit wait returns the outcome of the operation.
- **OVR-3** One notice per incident keeps the creator's terminal readable while the creator waits for other agents.
- **OVR-4** Facade Framework handles the prompts it causes, whether YOLO is on or off.
- **OVR-5** For unattended launches with YOLO on, Facade Framework disables updates if the CLI lets it do so for a single run.
  Launches through MCP `start_agent` have agent origin. Shell and VS Code launches have person origin, even when an
  agent types the Shell command. The operation decides the start policy because an unattended launch cannot rely on a
  person being there to answer native startup questions.
- **OVR-6** Each Facade home has its own programs, data and services. Homes on the same computer run independently and
  connect to each other like separate computers.
- **OVR-7** If the version and commit time both match, the selected build stays in use. Installation, upgrades, VS Code
  and SSH all use this order. The install and upgrade rules are in [network](network.md).
- **OVR-8** For MCP and plain Shell sends, MSG-18 reserves the last half second of the default time limit for the
  delivery receipt.

## Who owns what

| Responsibility | Who owns it |
| --- | --- |
| Models, reasoning, tools, sign-in and session contents | The CLI |
| Delegation, reporting, review and when to commit | Your prompts and skills |
| CLI installation, accounts and project files | You |
| An external application's processes and interface | The application |
| Commits, merges, reviews and worktree removal | Your Git tools. Facade Framework can create a worktree when starting an agent. |
| SSH configuration and account access | You. Connect the machines you control. |
| The CLI processes and their terminals | Facade Framework's keeper, one per Facade home |
| Agents, records, messages, screens, machine routes and the store | Facade Framework's daemon, one per Facade home |
| MCP lines between a CLI and the daemon | The relay, `facade-mcp` |
| Commands, output and exit codes for people and scripts | Shell, the `facade` program |
| The VS Code panel, workspace membership and Pins | Facade Extension |

The [architecture](../islands/architecture.md) maps the parts of Facade Framework in detail.

## Not done

- Facade Framework does not choose models, run tools, sign in to accounts or manage project files: the CLI and the
  person do.
- It does not commit, merge, review or remove worktrees.
- It does not configure SSH or accounts; it uses the SSH connections you set up.
- It does not upgrade the local machine on its own.

## Change guide

A change to a principle changes the product: it needs the owner's decision first
([ENG-30](../islands/engineering.md#while-the-owner-is-away)). Then update the rule here, the spec document that applies
it, and the code and tests its row names.
