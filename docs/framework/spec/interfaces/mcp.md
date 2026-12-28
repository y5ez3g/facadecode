# MCP

## Guide

Facade Framework serves eight MCP tools through `facade-mcp`, a stdio MCP server that relays to the daemon of its
Facade home. A managed agent's CLI gets its own `facade-mcp` from Facade Framework; any other MCP client can
register `facade-mcp` and joins as a Guest. This document is the contract of those tools: the server handshake,
the tool list, every argument and result field, the two roles and the failure reasons. The tool definitions the
server sends are [`tools.json`](../../../../framework/crates/base/src/texts/tools.json). How messages are delivered
is in [messaging](../messaging.md); the relay's link to the daemon is DAPI-30 in the [daemon API](daemon-api.md).
Facade Extension keeps no MCP contract of its own; this file decides.

```mermaid
flowchart LR
  M["Managed CLI"] -->|stdio| R1["facade-mcp with the run's credential"]
  G["Any MCP client"] -->|stdio| R2["facade-mcp without a credential"]
  R1 -->|relay hello, MCP lines| D[(Daemon)]
  R2 -->|relay hello, MCP lines| D
  D -->|verified actor: the managed agent| T[Eight tools]
  D -->|verified actor: a Guest| T
```

The daemon answers `initialize` and `tools/list` and runs each `tools/call` as the connection's verified actor: the
managed agent whose run started the relay, or a Guest that the connection becomes at its first tool call.

### Rules

1. **MCP-1** An external app registers `facade-mcp` as a stdio server, for example
   `{"mcpServers": {"facade": {"command": "facade-mcp"}}}`. The launcher uses its installation's Facade home;
   `FACADE_HOME` in the server's environment overrides it. `facade status` shows the launcher's path.
2. **MCP-2** `initialize` answers with the protocol version the client asked for when it is one of
   `2025-11-25`, `2025-06-18`, `2025-03-26` and `2024-11-05`, else the newest; with `serverInfo` named `facade`;
   with tools whose list does not change; and with `instructions` containing the managed run's or Guest's text.
   A managed run whose CLI supplies the text through its own channel (START-5) gets an empty string. Codex
   shows only the first line of the managed text before loading the tools, and cuts it at 250 characters. So that
   line holds the whole reply rule in at most 250 characters, including tool-name prefixes the client adds:
   reply to a message whose sender has an address in parentheses only with `send_message`, using that address
   and the message number; with no address, reply in the terminal. After sending, end the turn. Keep required
   replies pending until they arrive, and end the turn when a reply is needed. Do not wait within a turn by
   polling, sleeping or setting timers.
   A Guest learns to wait for replies and receive new messages with `read_messages`.
3. **MCP-3** `tools/list` gives the same eight tools to managed agents and Guests, in this order: `start_agent`,
   `list_agents`, `stop_agent`, `send_message`, `read_messages`, `read_screen`, `type_text`, `press_keys`. There
   are no others. The client decides when its model sees them. Each description starts with a line of at most
   120 UTF-16 units and fits within 1,000 UTF-8 bytes.
4. **MCP-4** A relay started with a run's private credential acts as that managed agent, proved on each call. A
   relay without one acts for a managed run only when its process ancestry and session evidence match (SEC-25).
   On reconnect it keeps the same proved run or Guest. A surviving pre-migration relay can establish its original
   run by the restricted proof in SEC-25. An unproved reconnect is refused. On its first connection a relay that
   proves no run can join as a Guest at its first tool call. The Guest gets a name and an inbox, reads YOLO from
   its machine's settings, appears in `list_agents` and can receive messages. A relay whose credential matches no
   run is refused at every tool call (SEC-19).
5. **MCP-5** Arguments are an object; absent means `{}`. Each argument has a JSON Schema type and no `oneOf`. A
   list or object may also arrive as JSON text. Every problem of a call is reported together as
   `invalid_argument`, missing arguments first. Missing arguments are one item in their existing comma-separated
   order. Each collected problem keeps its wording and punctuation on its own line, followed by the independent
   final line "The request was not executed." Lines have single newline separators, without a header or blank
   lines. This declaration belongs only to this non-executed argument-validation path. A renamed argument names its
   replacement: `read_screen` `last` is `lines`, `start_agent` `path` and `location_id` are `folder`.
6. **MCP-6** Every result is one JSON object, both as text and as `structuredContent`: `{"status": "success"}`
   with `data` when there are facts, or `{"status": "failure", "reason", "message"}` with optional `data`. A
   failure sets `isError`. The message says what went wrong, whether anything was done and what to do next.
   A reconnect without a saved or recoverable native binding gets a refusal with instructions to reopen the MCP
   server or to run `facade stop AGENT` followed by `facade resume -d AGENT`. The daemon
   includes a reload command only if it can trace the relay through the expected process chain to a managed run
   and the CLI defines a command. For Qoder, the command is `/mcp reload` (SEC-25).
   For `not_found` with a program-not-on-PATH detail, MCP presents recognized login-shell advice as a
   direct action. It converts the message and its existing `login_shell` text together only when the
   complete hint matches the message suffix before any Available CLIs line. It retains the setting,
   program, source location, folder, available list and shell facts; unmatched advice stays unchanged.
   The daemon API and Shell keep their original text and separate Tip line.
7. **MCP-7** The relay gives each call a request ID made of its process and the call's ID, so a call it repeats to
   a new daemon joins the original start or send. Tools take no request ID from the model.
8. **MCP-8** `start_agent` returns at launch with `data.id` (the address), `name`, `folder` and `machine_id`, and
   `warning` while the agent's machine runs Facade Framework outside a Windows desktop (START-65). A
   managed caller's start defaults to its own folder and passes on its environment and terminal colors; a Guest's
   defaults to the login home. The prompt is the new agent's first message; if it cannot be delivered, a notice
   says so.
9. **MCP-9** `list_agents` gives `agents` (running managed agents and online Guests) and `machines`. It wakes
   sleeping machines and answers within its 10 seconds with the machines that answered; a machine row gives the
   `selector` and `clis` for `start_agent`, or `status`, `cli_error` or `error` saying why not.
   An agent leaves `list_agents` once its holder accepts the stop and returns if stopping fails (DAPI-13).
   The CLI list reads the settings and checks for executable files on each lookup, so an install or removal on
   the existing search path appears in the next listing. On Unix, discovery that needs login defaults waits for
   the first login shell read and uses those defaults while later reads refresh them in the background. The first
   lookup at least one second after a completed read triggers a refresh. Login configuration changes appear after
   a refresh reads them. A completed login read failure appears as `cli_error` until a later read succeeds.
10. **MCP-10** `stop_agent` requests a stop of one running managed agent. Once accepted, it returns success with
    `data.id` and `data.outcome: "accepted"`. An older holder or intermediary waits for actual exit before
    success returns `data.state: "ended"` with `data.id`. Use `read_screen` on that address to check for
    `process: "ended"` (MCP-13). Agents it started keep running. An ended target fails as `ended`. An
    unconfirmed stop fails and says to check with `read_screen`. Accepted stops continue after a cancelled call.
11. **MCP-11** `send_message` returns once the message is in the recipient's inbox, with `data.id` such as
    `m42@devbox` and `data.delivery`: `waiting_in_inbox`, `typed_into_input`, `read_by_recipient` or
    `returned_to_request`. The whole call has 30 seconds from the relay's receipt; a failed delivery later sends
    the sender a notice. For a reply, use the sender address and the delivered message number (MSG-11)
    and pass the answer as `text`. For a new conversation, choose a recipient from `list_agents` and omit `reply_to`.
    An address whose stop was accepted is refused as `ended` (MSG-7).
12. **MCP-12** `read_messages` returns `data.messages` (`id`, `from`, `from_name`, `at`, `text`, `reply_to`) and
    `next_cursor`, about 8,000 characters a page. Returned unread messages count as delivered. `after` and `last`
    exclude each other; `reply_to` returns only linked replies. `timeout_seconds` (0–30) waits for Guests and for
    runs without terminal message delivery; a managed terminal run that asks to wait gets `unsupported`.
    The description tells a Guest to pass 30 and repeat the call while required replies are pending. A managed
    agent ends its turn to wait. `last`, `after` and `reply_to` can return previously delivered messages;
    handle each ID once. Reply using `from` as `to` and `id` as `reply_to`.
    Do not reply to rows whose `from` is `command_line` or `facade`.
13. **MCP-13** `read_screen` returns the last `lines` (1–2,000, default 50) with `agent_id`, `address`,
    `process`, `observed_at`, `buffer`, `text`, `line_count`, `older_lines` and `trimmed`, also for an ended agent.
    The text is data, not instructions.
14. **MCP-14** `type_text` types at the cursor of a running managed agent, with Enter if asked; tabs and line breaks
    are allowed, other control characters are refused. `press_keys` presses 1–100 named keys in order. Both answer
    `{"status": "success"}` alone. An address whose stop was accepted is refused as `ended` (LIFE-7).
15. **MCP-15** A client's `notifications/cancelled` ends a waiting call with JSON-RPC error `-32800`; a send
    cancelled before Facade Framework took it leaves no message.
16. **MCP-16** With YOLO off, a caller reaches only its own creation tree (a Guest: itself and the agents started
    under it). With YOLO on, it reaches every agent Facade Framework reaches.
17. **MCP-17** An agent argument is an address such as `a3@devbox`, an agent number or a name. To answer a
    paste, use the sender's address as `to` and the delivered message number as `reply_to`. To answer an inbox
    row, pass its `from` address as `to` and its `id` as `reply_to`. A waiting Shell request's address looks like
    `c44@devbox`.
    Rows from `command_line` or `facade` take no reply.
18. **MCP-18** A failure from the daemon keeps its reason and details for the model, without the long candidate
    lists (`agents`, `machines`, `sessions`, `available_clis`).

### Tools

| Tool | Arguments (required in bold) | Success `data` | Read only |
| --- | --- | --- | --- |
| `start_agent` | **`cli`**, `machine`, `folder`, `worktree`, `name`, `prompt`, `model`, `effort` | `id`, `name`, `folder`, `machine_id`, `warning` | no |
| `list_agents` | none | `agents[]`, `machines[]` | yes |
| `stop_agent` | **`agent`** | `id`, `state` | no (destructive, idempotent) |
| `send_message` | **`to`**, **`text`**, `reply_to` | `id`, `delivery` | no |
| `read_messages` | `after`, `last` (1–100), `reply_to`, `timeout_seconds` (0–30, default 0) | `messages[]`, `next_cursor` | no: reading delivers |
| `read_screen` | **`agent`**, `lines` (1–2,000, default 50) | `agent_id`, `address`, `process`, `observed_at`, `buffer`, `text`, `line_count`, `older_lines`, `trimmed` | yes |
| `type_text` | **`agent`**, **`text`**, `enter` (default false) | none | no |
| `press_keys` | **`agent`**, **`keys`** (1–100) | none | no |

`list_agents` rows: an agent has `id`, `name`, `type` (`managed` or `guest`), `state`, `cli`, `title` when the CLI
set one, `folder` and `started_at`; a machine has `machine_id`, `short_id`, `name`, `selector`, `state`, `status`,
and when known `build`, `last_seen`, `ssh_error`, `error`, `clis` or `cli_error`. A `cli` is a built-in name
(`claude`, `codex`, `agy`, `muse`, `opencode`, `pi`, `devin`, `grok`, `kiro-cli`, `qoder`, `omp`, `copilot`) or one a
machine's settings add. A `prompt` or message text is
nonblank, up to 8,000 characters and 540 lines; a start without a first message leaves `prompt` out. Key names:
Enter, Esc, Tab, Shift+Tab, Backspace, Delete, Up, Down, Left, Right, Home, End, PageUp, PageDown, Space, Ctrl+A
to Ctrl+Z, or one non-control character; names ignore case.

### Roles

| | Managed agent | Guest |
| --- | --- | --- |
| Who | The CLI of a run Facade Framework started | Any other MCP client using `facade-mcp` |
| Identity | The run's agent, proved by its private credential on each call | Given at the first tool call: a name from the name pool and an inbox |
| YOLO | Read from its machine's settings at start or resume | Read from its machine's settings at its first tool call, then kept |
| Instructions | The run's managed instructions | The Guest instructions |
| Replies arrive | Typed into its input as messages (terminal delivery) | Through `read_messages`, waiting up to 30 seconds |
| `start_agent` default folder | Its own folder; the new agent inherits its terminal colors | The machine's login home; the CLI's default theme |
| Can be stopped by tools | Yes | No: `stop_agent` refuses a Guest |

### Failure reasons

| Reason | When |
| --- | --- |
| `invalid_argument` | Missing, unknown or invalid arguments, all reported together; the request was not executed |
| `unsupported` | An unknown tool; a timed `read_messages` in a managed terminal run; a target without the capability |
| `timeout` | A send whose 30 seconds ran out before Facade Framework could take it, or a read wait with no message |
| `reply_timeout` | A `read_messages` with `reply_to` that got no linked reply in time; `data.id` names the original |
| `not_found`, `ambiguous_reference`, `ended`, `refused`, `unavailable`, `partial_input`, `capacity_exceeded`, `configuration_invalid`, `worktree_failed`, `upgrading` | The daemon's reasons, as the [daemon API](daemon-api.md) lists them, with their details |

### Scenarios

- A managed agent calls `start_agent` with `{"cli":"codex","prompt":"Review the diff"}`. Facade Framework starts
  Codex in the caller's folder and returns its address at launch. The reply arrives later as a message typed into
  the caller's input.
- A Guest calls `send_message` to `a3@devbox`, then `read_messages` with `{"timeout_seconds":30}` until the reply
  arrives. It sees the reply with `reply_to` naming its message.
- A model calls `read_screen` with `{"agent":"a3","last":20}`. It gets `invalid_argument`:

  ```text
  Unknown argument 'last' for read_screen. Use 'lines'
  The request was not executed.
  ```
- A managed agent calls `read_messages` with `timeout_seconds: 10`. It gets `unsupported`, telling it to end its turn
  so the message can be typed into its input.

### Why it works this way

- One envelope for every tool keeps models from parsing eight result shapes; the text and the structured content
  are the same object.
- Reporting every argument problem at once saves a model several failed calls.
- The relay, not the model, owns request IDs, so a reconnect cannot start an agent twice or send a message twice.
- A managed terminal run receives messages in its input, so a waiting read there would compete with delivery.

### Not done

- No other tools: no rename, message cancel, operation query, batch stop or worktree removal.
- No progress notifications and no `listChanged` updates.
- No MCP over the network; a remote agent is reached through its machine's daemon.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| MCP-1 | WHEN `facade-mcp` starts without `FACADE_HOME`, THE relay MUST use its installation's home. | `framework/crates/relay/src/main.rs`; `framework/crates/base/src/platform/service/mod.rs` `installed_facade_home` | `framework/tests/tests/guests.rs` `the_installed_shell_and_relay_select_their_own_facade_home` | implemented |
| MCP-2 | WHEN a client sends `initialize`, THE server MUST answer the asked protocol version if known, else the newest. THE server MUST give the Guest text to a Guest, the empty string to a managed run with its own instruction channel, and the managed text to other managed runs. THE managed text's first line MUST, within 250 characters including client tool-name prefixes, say to reply to a message whose sender has an address in parentheses only with `send_message` using that address and message number, otherwise in the terminal, and to end the turn after sending. THE managed text MUST track required replies before completion, end the turn when a reply is needed, and prohibit waiting within a turn. | `framework/crates/daemon/src/access/mcp/lines.rs` `initialize`, `MCP_VERSIONS`; `framework/crates/daemon/src/access/relays/mod.rs` `relay`; `framework/crates/base/src/texts/instructions.rs` | `framework/crates/daemon/src/access/mcp/lines.rs` `initialize_answers_the_version_asked_for_or_the_newest`; `framework/crates/base/src/texts/instructions.rs` `the_first_line_gives_codex_the_whole_reply_rule`, `the_guest_instructions_give_both_inbox_flows`; `framework/tests/tests/mcp_runs.rs` `mcp_2_start_5_a_muse_code_run_gets_its_server_by_c_unless_its_project_names_one`, `framework/tests/tests/mcp.rs` `mcp_2_facade_mcp_serves_its_agent_until_its_input_ends` | implemented |
| MCP-3 | WHEN a client lists tools, THE server MUST return the eight definitions of `tools.json` in their order, the same for every role. THE descriptions MUST fit within 1,000 UTF-8 bytes, with a first line of at most 120 UTF-16 units. | `framework/crates/base/src/texts/tools.rs` `DEFINITIONS`; `framework/crates/daemon/src/access/mcp/mod.rs` `TOOLS`; `framework/crates/daemon/src/access/mcp/lines.rs` `list_tools` | `framework/crates/daemon/src/access/mcp/mod.rs` `the_tools_are_the_eight_in_their_order`; `framework/crates/base/tests/model_text_limits.rs` `model_texts_fit_client_limits`; `framework/tests/tests/mcp.rs` `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records`, `mcp_3_each_cli_s_guest_server_responds_as_its_golden_file_records` | implemented |
| MCP-4 | WHEN a call arrives, THE daemon MUST verify the actor. IF a native relay reconnects, THEN THE daemon MUST use its verified prior actor or the original run proved under SEC-25. IF it cannot prove an actor on reconnect, or its credential matches no run, THEN THE daemon MUST refuse the call and MUST NOT create a Guest. | `framework/crates/daemon/src/access/mcp/verified.rs` `Verified::actor`, `credential`; `framework/crates/daemon/src/access/relays/mod.rs` `Daemon::relay_run`, `Daemon::prove_native_relay` | `framework/tests/tests/guests.rs` `an_mcp_client_joins_as_a_member_reads_its_messages_and_leaves_with_its_relay`; `framework/tests/tests/mcp_relay.rs` `mcp_4_sec_25_start_4_a_native_relay_binds_only_to_the_cli_that_is_its_exact_parent`, `mcp_4_6_sec_25_only_a_proved_native_relay_from_schema_eight_recovers_without_a_saved_binding` | implemented |
| MCP-5 | IF a call's arguments have any problem, THEN THE server MUST answer one `invalid_argument` naming every problem, missing arguments first, and MUST NOT act. THE message MUST keep missing arguments as one comma-separated item and each collected problem's wording, punctuation and order, joining the items with single newlines and ending with the independent line "The request was not executed." THE declaration MUST be limited to this non-executed argument-validation path. | `framework/crates/daemon/src/access/mcp/mod.rs` `validate`, `Problems`; `framework/crates/daemon/src/access/mcp/schema.rs` `read_arguments` | `framework/crates/daemon/src/access/mcp/schema.rs` `every_problem_is_reported_together`, `arguments_get_their_defaults_and_lists_may_come_as_text`; `framework/crates/daemon/src/access/mcp/mod.rs` `read_screen_requires_an_agent_and_defaults_lines_to_fifty`; `framework/tests/tests/mcp.rs` `mcp_5_11_msg_1_mcp_sends_acknowledge_the_inbox_and_reject_removed_arguments` | implemented |
| MCP-6 | WHEN a tool answers, THE server MUST send the same envelope as text and `structuredContent`, with `isError` true exactly for a failure. IF a native reconnect has no saved or recoverable binding, THEN the refusal MUST explain how to reopen the MCP server. | `framework/crates/daemon/src/access/mcp/envelope.rs` `success`, `failure`; `framework/crates/daemon/src/access/mcp/replies.rs` `tool_result`; `framework/crates/daemon/src/access/relays/mod.rs` `native_reconnect_required` | `framework/crates/daemon/src/access/mcp/envelope.rs` `the_envelope_holds_status_and_data_or_reason_and_message`; `framework/tests/tests/mcp_relay.rs` `mcp_4_6_sec_25_only_a_proved_native_relay_from_schema_eight_recovers_without_a_saved_binding` | implemented |
| MCP-7 | WHEN the relay repeats a call to a new daemon, THE daemon MUST treat it as the original request by the relay's request ID. | `framework/crates/daemon/src/access/mcp/mod.rs` `ToolCall::of`; `framework/crates/daemon/src/access/mcp/lines.rs` `Replay` | `framework/tests/tests/mcp_relay.rs` `mcp_7_a_relay_replay_past_its_first_deadline_answers_only_an_existing_receipt`, `mcp_7_term_16_a_relay_replay_past_its_first_deadline_writes_no_keys` | implemented |
| MCP-8 | WHEN a managed agent calls `start_agent` without `folder`, THE daemon MUST start in the caller's folder with its environment and terminal colors; THE tool MUST return at launch with `id`, `name`, `folder` and `machine_id`, and `warning` where START-65 says. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `start`; `framework/crates/daemon/src/access/mcp/agent_tools.rs` `check_start`, `start_daemon_refused` | `framework/tests/tests/mcp_runs.rs` `mcp_8_an_agent_started_through_facade_mcp_gets_its_creator_s_environment`; `framework/crates/daemon/src/access/mcp/mod.rs` `start_agent_checks_folder_and_worktree_before_dispatch`; `framework/crates/daemon/src/access/mcp/agent_tools.rs` `a_start_failure_names_the_folder_of_its_kept_worktree` | implemented |
| MCP-9 | WHEN `list_agents` runs, THE daemon MUST wake the reachable machines and answer within the call's 10 seconds with the rows that answered, keeping time to list their CLIs. WHEN discovery uses Unix login defaults, THE executing daemon MUST share its first login read and refresh those defaults on later lookups as described above. THE daemon MUST check executable availability for each listing. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `list`, `ROSTER_MARGIN`; `framework/crates/daemon/src/access/mcp/daemon_calls.rs` `CALL_TIMEOUT`; `framework/crates/daemon/src/control/launch/login_inventory.rs` `LoginInventory::context` | `framework/tests/tests/mcp.rs` `mcp_9_mcp_cli_names_match_the_managed_and_guest_default_start_contexts`, `mcp_9_mcp_discovery_checks_executables_on_each_listing`, `mcp_9_mcp_remote_cli_lookup_preserves_the_roster_when_settings_fail` | implemented |
| MCP-10 | WHEN `stop_agent` is accepted, THE tool MUST return `data.outcome: "accepted"`. WHEN a route sends only the final response, THE tool MUST wait for it and return `data.state: "ended"` for a confirmed exit. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `stop` | `framework/tests/tests/mcp.rs` `mcp_10_a_stop_reports_acceptance_before_the_run_exits` | implemented |
| MCP-11 | WHEN `send_message` runs, THE tool MUST answer within 30 seconds of the relay's receipt, returning the message address once it is in the recipient's inbox, or `timeout` if nothing was sent. THE description MUST identify the parenthesized sender address as `to` and the delivered message number as `reply_to`. It MUST say to omit `reply_to` for a new conversation. | `framework/crates/daemon/src/access/mcp/message_tools.rs` `send_verified`, `sent_result`; `framework/crates/daemon/src/records/time_limits.rs` `SEND_TIMEOUT`; `framework/crates/base/src/texts/tools.json` | `framework/tests/tests/mcp.rs` `mcp_5_11_msg_1_mcp_sends_acknowledge_the_inbox_and_reject_removed_arguments`, `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records` | implemented |
| MCP-12 | IF a managed run with terminal message delivery asks `read_messages` to wait, THEN THE tool MUST answer `unsupported` without reading. WHEN a page is returned, THE daemon MUST mark its unread messages delivered. THE description MUST tell Guests to pass timeout 30 and repeat while required replies are pending, and managed agents to end their turn to wait. THE description MUST say to handle each ID once, reply using the row's `from` and `id`, and not reply to rows whose `from` is `command_line` or `facade`. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `read`, `inbox_timeout`; `framework/crates/daemon/src/access/mcp/inbox_page.rs` `project_inbox`; `framework/crates/base/src/texts/tools.json` | `framework/crates/daemon/src/access/mcp/lines.rs` `a_timed_read_is_refused_only_with_terminal_message_delivery`; `framework/tests/tests/mcp.rs` `mcp_12_a_managed_read_delivers_only_whole_inline_messages`, `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records` | implemented |
| MCP-13 | WHEN `read_screen` runs without `lines`, THE tool MUST return the last 50 lines inline, complete, also for an ended agent. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `screen` | `framework/crates/daemon/src/access/mcp/mod.rs` `read_screen_requires_an_agent_and_defaults_lines_to_fifty`; `framework/tests/tests/mcp.rs` `mcp_13_term_10_12_a_long_screen_is_complete_and_inline` | implemented |
| MCP-14 | IF `type_text` holds a control character other than tab or line break, or `press_keys` holds an unknown key or more than 100, THEN THE tool MUST refuse the whole call before typing. | `framework/crates/daemon/src/access/mcp/terminal_tools.rs` `check_text`, `check_keys`, `input_failure` | `framework/tests/tests/mcp.rs` `mcp_14_term_16_press_keys_checks_normalized_batches_before_typing`; `framework/crates/base/src/key_input.rs` `the_mcp_schema_advertises_the_public_keys_and_limit` | implemented |
| MCP-15 | WHEN the client cancels a waiting call, THE server MUST answer JSON-RPC error -32800, and a send not yet taken MUST leave no message. | `framework/crates/daemon/src/access/mcp/lines.rs` `cancel`, `CANCELLED`, `call_tool` | `framework/tests/tests/mcp_relay.rs` `mcp_15_a_send_cancelled_over_a_relay_connection_leaves_no_message` | implemented |
| MCP-16 | WHILE the caller's YOLO is off, THE daemon MUST refuse targets outside its creation tree. | `framework/crates/daemon/src/network/machines.rs` `agent_caller` | `framework/tests/tests/yolo.rs` `an_agent_whose_run_has_yolo_off_reaches_only_its_creation_tree`, `a_guest_takes_yolo_from_the_settings_file_as_it_joins_for_its_reach` | implemented |
| MCP-17 | WHEN a tool reads an agent or message address, THE server MUST accept an address, a number or a name, and message numbers with or without the legacy `#`. THE inbox description MUST tell the caller which row fields to copy into `to` and `reply_to` and which sender roles take no reply. | `framework/crates/base/src/protocol/address/selector.rs` `parse_agent_address`, `parse_message_address`; `framework/crates/daemon/src/access/mcp/addresses.rs`; `framework/crates/base/src/texts/tools.json` | `framework/crates/daemon/src/access/mcp/inbox_page.rs` `message_roles_use_unique_names_then_prefixes_or_exact_ids`; `framework/tests/tests/mcp.rs` `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records` | implemented |
| MCP-18 | WHEN the daemon refuses a call, THE tool MUST keep the daemon's reason and details and drop the candidate lists. | `framework/crates/daemon/src/access/mcp/envelope.rs` `tool_error`, `refusal` | `framework/crates/daemon/src/access/mcp/envelope.rs` `daemon_refusals_keep_their_canonical_reason_and_details` | implemented |

### Invariants

- Every role sees the same eight tool definitions; only identity and defaults differ.
- A failed validation does nothing.
- One envelope shape for all tools; the text parses to exactly `structuredContent`.
- A repeated request ID never acts twice.

### Change guide

- Tool names, descriptions and input schemas: `framework/crates/base/src/texts/tools.json`. Handlers:
  `framework/crates/daemon/src/access/mcp/`. Instructions: `framework/crates/base/src/texts/instructions.rs`.
- The golden answers `framework/tests/golden/mcp-responses.json` and `mcp-guest-responses.json` record each tool's
  answer; run `cargo test -p facade-scenarios --test 'mcp*' --test guests` and `cargo test -p facade-daemon --lib mcp`.
- A change of a tool's arguments or result is a published contract change: follow DAPI-41's compatibility rule and
  update this file.

### Pitfalls

- A tool must not take a `request_id` from the model: the relay owns it (MCP-7).
- A managed terminal run must not wait in `read_messages`; its messages arrive as input (MCP-12).

### Inconsistencies and open questions

- `framework/crates/daemon/src/access/mcp/result_files.rs` still cleans `framework/results/`, which current tools no longer
  write because results are inline. Options: keep the cleanup for files left by older builds, or remove it with a
  storage note.
- Known issues from the review of the reply wording (owner decision: keep, with no added code):
  - A Copilot run started by an earlier build, with the person's `--allow-all-mcp-server-instructions`, gets empty
    instructions if its relay initializes again after an upgrade, because Copilot now takes them from its run file
    (`framework/crates/daemon/src/access/relays/mod.rs`).
  - The Guest text says to answer each received message, so a Guest may answer a plain Shell message (`from` is
    `command_line`). Facade refuses that send with a clear error, and the read_messages description names the
    exception (MCP-12, MCP-17).
  - A native managed relay that initializes before its session proof arrives gets the Guest text first; this
    predates the reply wording (MCP-2).
  - A Copilot child that a run starts into another Facade home keeps the parent's instructions folder beside its own
    (START-57).
  - An explicitly empty `COPILOT_CUSTOM_INSTRUCTIONS_DIRS` gets an empty first entry before the run's folder.
- Known issues of 0.0.4 (owner decision 2026-12-02: keep them, work on them in 0.0.5). Each CLI ran its cheapest
  model, about 5 runs per case on 2026-12-02. In brackets: 0.0.3 on the same day, machine and model.
  - Some CLIs answer an addressed 📨 message in their terminal instead of calling send_message, so the sender gets no
    reply. Replies through send_message:
    - Kiro (qwen3-coder-next, low effort): from an agent 0 of 5 (5 of 5); from the Shell with a reply address 0 of 5
      (5 of 5). With high effort: 1 of 5 and 0 of 5. As a Guest: 4 of 5 (5 of 5).
    - OpenCode (mimo-v2.6-flash, free): from an agent 3 of 5 (5 of 5); from the Shell 0 of 5 (4 of 5).
    - Muse (muse-ember-1.0, its default max effort): from the Shell 2 of 5 (5 of 5).
    - Claude Code (claude-haiku-5-5, low effort): from the Shell 2 of 5 (4 of 4).
    - Oh My Pi (gpt-6-luna, low effort): from the Shell 0 of 2 (2 of 2).
  - Devin (swe-2-flash-medium) sometimes does not load Facade's tools in the turn, so it has no send_message and
    answers in its terminal. Replies through send_message: from an agent 4 of 5 (5 of 5); from the Shell 3 of 5
    (5 of 5).
  - Codex (gpt-6-luna, low effort) takes "command line" for an address. For a Shell message without a reply address,
    it called send_message to "command line" in 4 of 5 runs (0 of 5), and Facade refused the call.
- Known issues of 0.0.5 (owner decision: to be made by the owner before the release). On 2026-12-05, Codex 0.174.0
  (gpt-6-luna, low effort) and Claude Code 2.1.337 (claude-haiku-5-5, low effort) each ran 50 tasks in each of two
  setups: with only their own tools, and with one more MCP server that adds 120 tools. The pass mark is 95%: 29 of 30
  replies, and 10 of 10 for listing agents and for starting an agent.
  - Below the pass mark: Codex with only its own tools, replies 27 of 30 and listing agents 9 of 10; Codex with 120
    more tools, replies 24 of 30, listing agents 6 of 10 and starting an agent 9 of 10; Claude Code with 120 more
    tools, replies 28 of 30.
  - Most often, Codex answers an addressed 📨 message in its terminal instead of calling send_message, so the sender
    gets no reply. Codex also sometimes calls send_message to "command line" for a Shell message without a reply
    address; Facade refuses the call, and Codex then answers in its terminal.
  - In 10 runs each that ask two agents at once, models sent the agents more messages after their answers arrived,
    mostly thanks: Claude Code 16 in 7 runs (2 in 1 run with the 0.0.4 first line), Codex 6 in 1 run (none with the
    0.0.4 first line). In one more run, Codex asked an agent again twice before its answer arrived. The agents in
    these runs answer every message, so some exchanges went back and forth two or three times until the model
    stopped by itself.
