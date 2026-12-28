# Overview

## Guide

Facade Framework runs coding CLIs such as Claude Code and Codex as agents across your machines. It starts each CLI
in a terminal it keeps, reads what the CLI shows, types into it, delivers messages between agents, and gives every
CLI its tools over MCP. People use it from Shell (`facade`), agents and external applications from the MCP entry
point (`facade-mcp`), and VS Code through Facade Extension. This page says what the product is, the principles
that decide its behavior, and who owns what; the other spec documents specify each area.

```mermaid
flowchart LR
    P["person"] -->|Shell: facade| F["Facade Framework<br/>one per Facade home:<br/>keeper and daemon"]
    V["VS Code with<br/>Facade Extension"] -->|daemon protocol| F
    X["agents and external apps"] -->|MCP: facade-mcp| F
    F -->|starts, reads, types| C["coding CLIs"]
    F <-->|SSH| G["Facade Framework<br/>on another machine"]
```

### Rules

1. **OVR-1** People and agents have the same actions. Agents can inspect waiting terminals and respond with
   `press_keys` or `type_text`.
2. **OVR-2** Background failures earn a 🔔 notice. Calls return after their synchronous work. A background failure
   tells the calling agent what happened and how to continue. Successful background work is silent. An explicit wait
   reports its outcome in the return value.
3. **OVR-3** The watchdog reports one notice for each observed incident. The serving daemon measures a continuous
   30-second wait or Error state and tells the live creator. A replacement daemon starts a fresh interval. The
   creator also receives an immediate notice when the agent ends without that creator stopping it.
4. **OVR-4** YOLO controls native work prompts. Facade Framework handles the prompts it causes in either mode. With YOLO
   on, Facade Framework bypasses native work approvals where supported. For unattended launches in this mode, it also
   handles supported native startup questions.
5. **OVR-5** The initiating operation determines the start policy. MCP `start_agent` and Shell `start -d` and
   `resume -d` run unattended. Facade Framework disables updates for these launches where the CLI offers a per-run
   control. For a foreground Shell launch or a VS Code launch, the person answers native startup questions and the CLI
   handles updates. MCP `start_agent` has agent origin. Shell and VS Code have person origin, including Shell commands
   typed by agents.
6. **OVR-6** A Facade home is one installation. Its programs, data and services belong to that home. Its installed
   Shell and relay select that home by default. Set `FACADE_HOME` to select a different home.
7. **OVR-7** Newer builds replace older builds. Compare the numeric version first, then the source commit time. Equal
   ranks keep the selected build. Install, upgrade, VS Code and SSH share this order. On its own machine, only the
   person upgrades Facade Framework (installer, `facade upgrade`, Facade Extension); another machine upgrades it only
   through `machine add`, a start or a resume over a direct connection (NET-9). The install and upgrade rules are in
   [network](network.md).
8. **OVR-8** Stop, messages and the watchdog use 30 seconds. At paste start, allow the estimated transfer
   time plus 29.5 seconds for delivery. Keep a later deadline up to 300 seconds from paste start (MSG-55).
   Start and resume begin with a 30-second window that can grow with evidence of progress (START-44, START-46).
   Shell defaults to 30 seconds for `facade send --timeout` and accepts 1 to 300 seconds. Delivery can continue
   after the command stops waiting (MSG-55).

### Who owns what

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

The [architecture](../islands/architecture.md) maps these parts in detail.

The [Framework docs index](../README.md) lists the other spec documents, the interfaces and the rule ID prefixes.

### Scenarios

- You run `facade start -d codex` in a project folder. Facade Framework starts Codex unattended in a terminal its
  keeper holds and gives it the MCP tools. You see the agent's reference, and the agent appears in `facade list`, in
  VS Code and in every agent's `list_agents`.
- An agent you started waits for a permission answer for 30 seconds. Facade Framework sends its creator one 🔔 notice.
  The creator reads the agent's screen and answers with `press_keys`, as you would.
- You run `facade start --machine devbox codex` over a direct connection to a machine without Facade Framework.
  Facade Framework installs its own build there, then starts the agent. A later send to that agent wakes devbox with
  the build it has and installs nothing.

### Why it works this way

- **The same actions for people and agents** let an agent unblock another agent without a person.
- **One notice per incident, not per poll,** keeps an agent's terminal readable while it waits on helpers.
- **The operation decides the start policy** because an unattended launch cannot rely on a person being there to answer
  native startup questions.
- **One home is one installation,** so separate homes on one computer run independently and connect like separate
  computers.

### Not done

- Facade Framework does not choose models, run tools, sign in to accounts or manage project files: the CLI and the
  person do.
- It does not commit, merge, review or remove worktrees.
- It does not configure SSH or accounts; it uses the SSH connections you set up.
- It does not upgrade the local machine on its own.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| OVR-1 | THE MCP entry point MUST offer agents the terminal actions a person has, including `press_keys` and `type_text`. | `framework/crates/base/src/texts/tools.json`; `framework/crates/daemon/src/access/mcp/mod.rs` `TOOLS` | `framework/tests/tests/mcp.rs` `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records`, `sec_28_each_tool_responds_through_a_relay_connection_as_its_golden_file_records` | implemented |
| OVR-2 | WHEN background work fails after a call returned, THE daemon MUST send the calling agent one 🔔 notice that says what happened and how to continue, AND MUST NOT notify on success. | `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::send`; `framework/crates/daemon/src/bus/notices.rs` | `framework/tests/tests/notices.rs` `an_inbox_send_failure_reaches_the_managed_senders_inbox` | implemented |
| OVR-3 | WHEN a managed agent waits or is in Error continuously for 30 seconds, or ends without its creator stopping it, THE serving daemon MUST send the live creator one notice for that incident. | `framework/crates/daemon/src/bus/notices.rs` `WAIT_REPORT_DELAY` | `framework/tests/tests/notices.rs` `a_startup_permission_wait_and_prompt_failure_share_the_reserved_notice`, `a_creator_stop_is_silent_and_another_agents_stop_reports_the_end_once` | implemented |
| OVR-4 | WHERE YOLO is on, THE daemon MUST bypass the CLI's native work approvals where the CLI supports it. WHERE YOLO is on and the launch is unattended, THE daemon MUST handle supported native startup questions. | `framework/crates/kernel/src/interface/launch.rs` `YoloRule` | `framework/tests/tests/yolo.rs` `each_launch_reads_yolo_from_the_settings_file_and_keeps_it_for_its_run` | implemented |
| OVR-5 | WHEN MCP `start_agent`, Shell `start -d` or `resume -d` starts an agent, THE daemon MUST run it unattended. WHEN the Shell starts an agent in the foreground or VS Code starts an agent, THE daemon MUST leave native startup questions for the person to answer and let the CLI handle updates. | `framework/crates/daemon/src/control/launch/mod.rs` `shell_unattended` | none | implemented |
| OVR-6 | THE Shell and relay MUST select their installation's Facade home by default, and `FACADE_HOME` WHEN set. | `framework/crates/base/src/platform/paths/mod.rs` `facade_home` | none | implemented |
| OVR-7 | WHEN two builds meet, THE newer by numeric version and then commit time MUST be kept, AND a machine MUST change build only by the person's installer, `facade upgrade` or Facade Extension there, or by another machine's `machine add`, start or resume over a direct connection (NET-9, NET-45). | `framework/crates/base/src/platform/build.rs` `compare`, `takes_over`; `framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_action` | `framework/tests/tests/machines_add.rs` `net_12_ovr_7_ssh_refuses_a_newer_remote_home_before_serving`, `framework/tests/tests/machines_versions.rs` `dapi_15_life_6_net_29_ovr_7_operations_on_an_older_machine_s_agent_do_not_upgrade_it`, `dapi_36_net_9_10_ovr_7_sec_40_a_start_through_another_machine_installs_nothing_behind_it`, `dapi_15_net_9_11_25_42_ovr_7_sec_40_a_query_that_names_a_machine_installs_nothing`, `dapi_15_37_net_34_ovr_7_shell_19_a_foreground_connection_installs_nothing`, `dapi_44_net_9_48_ovr_7_start_58_a_start_upgrades_an_older_machine_it_is_already_connected_to`, `dapi_44_net_49_ovr_7_a_start_whose_upgrade_fails_says_why_and_the_open_session_still_serves`, `dapi_44_net_13_50_ovr_7_a_start_behind_a_query_s_connection_still_upgrades_the_older_machine` | implemented |
| OVR-8 | THE default waits for stop, messages and the watchdog MUST be 30 seconds. At paste start delivery MUST allow the estimated transfer time plus 29.5 seconds and retain a later deadline, capped at 300 seconds from paste start (MSG-55). Startup and resume MUST use START-44 through START-46. Shell `send --timeout` MUST default to 30, MUST accept 1 to 300 seconds and MUST bound only the command's wait (MSG-55). | `framework/crates/daemon/src/bus/notices.rs` `WAIT_REPORT_DELAY`; `framework/crates/facade/src/arguments.rs` | none | implemented |

### Invariants

- A Facade home has one keeper and one daemon (ARCH-17), and its programs, data and services belong to it (OVR-6).
- No operation downgrades a machine, and only a direct connection installs on one (OVR-7).

### Change guide

A change to a principle changes the product: it needs the owner's decision first ([ENG-30](../islands/engineering.md#while-the-owner-is-away)).
Then update the rule here, the spec document that applies it, and the code and tests its row names.

### Pitfalls

- **An install rule wider than stated.** The foreground `machine connect` installed and upgraded, beyond the three
  operations OVR-7 names; it now only wakes (`d6e02007d`).
- **An upgrade a start skipped.** A start onto a machine already connected with an older build ran on that build
  (`46bf81a6b`), and one whose upgrade failed did too (`0edc59821`); both now upgrade or fail with the install's error.

### Inconsistencies and open questions

- **OVR-5, OVR-6 and OVR-8 have no test** that checks the rule as a whole; the scenario tests cover parts of them.
  Options: add a scenario per rule, or accept the partial coverage.
