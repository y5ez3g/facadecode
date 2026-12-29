# MCP

This page defines Facade Framework's eight MCP tools. The `facade-mcp` server accepts calls over stdio and forwards them
to the daemon for its Facade home. Facade Framework supplies the server to managed CLIs. Other MCP clients can register
it to join as Guests.

Read this page before you change a tool, its arguments or results, or the server's instructions. The server sends the
definitions in [`tools.json`](../../../../framework/crates/base/src/texts/tools.json), with the names of the built-in
CLIs filled in for `start_agent`. These definitions are part of this contract. See [messaging](../messaging.md) for
delivery and DAPI-30 in the [daemon API](daemon-api.md) for the relay's connection to the daemon.

## Rules

| ID | Rule | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| MCP-1 | WHEN `facade-mcp` starts without `FACADE_HOME`, THE relay MUST use its installation's home. | `framework/crates/relay/src/main.rs`; `framework/crates/base/src/bootstrap/service/mod.rs` `installed_facade_home` | `framework/tests/tests/guests.rs` `the_installed_shell_and_relay_select_their_own_facade_home` | implemented |
| MCP-2 | WHEN a client sends `initialize`, THE server MUST answer the asked protocol version if known, else the newest. THE server MUST give the Guest text to a Guest, the empty string to a managed run with its own instruction channel, and the managed text to other managed runs. THE managed text's first line MUST, within 250 characters including client tool-name prefixes, say to reply to a message whose sender has an address in parentheses only with `send_message` using that address and message number, otherwise in the terminal, and to end the turn after sending. THE managed text MUST track required replies before completion, end the turn when a reply is needed, and prohibit waiting within a turn. | `framework/crates/daemon/src/access/mcp/lines.rs` `initialize`, `MCP_VERSIONS`; `framework/crates/daemon/src/access/relays/mod.rs` `RelayServices::verify_run`; `framework/crates/base/src/texts/instructions.rs` | `framework/crates/daemon/src/access/mcp/lines.rs` `initialize_answers_the_version_asked_for_or_the_newest`; `framework/crates/base/src/texts/instructions.rs` `the_first_line_holds_the_whole_reply_rule`, `the_guest_instructions_give_both_inbox_flows`; `framework/crates/drivers/src/codex/launch.rs` `the_first_line_of_the_instructions_fits_in_what_codex_shows`; `framework/tests/tests/mcp_runs.rs` `mcp_2_start_5_a_muse_code_run_gets_its_server_by_c_unless_its_project_names_one`, `framework/tests/tests/mcp.rs` `mcp_2_facade_mcp_serves_its_agent_until_its_input_ends` | implemented |
| MCP-3 | WHEN a client lists tools, THE server MUST return the eight definitions of `tools.json` in their order, the same for every role. THE descriptions MUST fit within 1,000 UTF-8 bytes, with a first line of at most 120 UTF-16 units. | `framework/crates/base/src/texts/tools.rs` `DEFINITIONS`, `definitions`; `framework/crates/daemon/src/access/mcp/mod.rs` `TOOLS`; `framework/crates/daemon/src/access/mcp/lines.rs` `list_tools` | `framework/crates/daemon/src/access/mcp/mod.rs` `the_tools_are_the_eight_in_their_order`; `framework/crates/base/tests/model_text_limits.rs` `model_texts_fit_client_limits`; `framework/tests/tests/mcp.rs` `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records`, `mcp_3_each_cli_s_guest_server_responds_as_its_golden_file_records` | implemented |
| MCP-4 | WHEN a call arrives, THE daemon MUST verify the actor. IF a native relay reconnects, THEN THE daemon MUST use the actor previously verified for that relay. IF it cannot prove an actor on reconnect, or its credential matches no run, THEN THE daemon MUST refuse the call and MUST NOT create a Guest. | `framework/crates/daemon/src/access/mcp/verified.rs` `Verified::actor`, `credential`; `framework/crates/daemon/src/access/relays/mod.rs` `Access::relay_run`, `Access::prove_native_relay`; `framework/crates/daemon/src/control/guests/presence.rs` `Control::join_guest` | `framework/tests/tests/guests.rs` `an_mcp_client_joins_as_a_member_reads_its_messages_and_leaves_with_its_relay`, `a_relay_that_reconnects_does_not_join_as_a_second_guest`; `framework/tests/tests/mcp_relay.rs` `mcp_4_sec_25_start_4_a_native_relay_binds_only_to_the_cli_that_is_its_exact_parent` | implemented |
| MCP-5 | IF a call's arguments have any problem, THEN THE server MUST answer one `invalid_argument` naming every problem, missing arguments first, and MUST NOT act. THE message MUST keep missing arguments as one comma-separated item and each collected problem's wording, punctuation and order, joining the items with single newlines and ending with the independent line "The request was not executed." THE declaration MUST be limited to this non-executed argument-validation path. | `framework/crates/daemon/src/access/mcp/mod.rs` `validate`; `framework/crates/daemon/src/access/mcp/schema.rs` `Problems`, `read_arguments` | `framework/crates/daemon/src/access/mcp/schema.rs` `every_problem_is_reported_together`, `arguments_get_their_defaults_and_lists_may_come_as_text`; `framework/crates/daemon/src/access/mcp/mod.rs` `read_screen_requires_an_agent_and_defaults_lines_to_fifty`; `framework/tests/tests/mcp.rs` `mcp_5_11_msg_1_mcp_sends_acknowledge_the_inbox_and_reject_removed_arguments` | implemented |
| MCP-6 | WHEN a tool answers, THE server MUST send the same envelope as text and `structuredContent`, with `isError` true exactly for a failure. IF a native relay reconnects without a saved binding, THEN the refusal MUST explain how to reopen the MCP server. | `framework/crates/daemon/src/access/mcp/envelope.rs` `success`, `failure`; `framework/crates/daemon/src/access/mcp/replies.rs` `tool_result`; `framework/crates/daemon/src/access/relays/mod.rs` `native_reconnect_required` | `framework/crates/daemon/src/access/mcp/envelope.rs` `the_envelope_holds_status_and_data_or_reason_and_message`; `framework/tests/tests/mcp_relay.rs` `mcp_6_sec_25_a_reconnecting_native_relay_needs_a_saved_binding_to_make_calls` | implemented |
| MCP-7 | WHEN the relay repeats a call to a new daemon, THE daemon MUST treat it as the original request by the relay's request ID. | `framework/crates/daemon/src/access/mcp/mod.rs` `ToolCall::of`; `framework/crates/daemon/src/access/mcp/lines.rs` `Replay` | `framework/tests/tests/mcp_relay.rs` `mcp_7_a_relay_replay_past_its_first_deadline_answers_only_an_existing_receipt`, `mcp_7_term_16_a_relay_replay_past_its_first_deadline_writes_no_keys` | implemented |
| MCP-8 | WHEN a managed agent calls `start_agent` without `folder`, THE daemon MUST start in the caller's folder with its environment and terminal colors; THE tool MUST return at launch with `id`, `name`, `folder` and `machine_id`, and `warning` where START-65 says. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `start`; `framework/crates/daemon/src/control/start.rs` `start`; `framework/crates/daemon/src/access/mcp/agent_tools.rs` `check_start`, `start_daemon_refused` | `framework/tests/tests/mcp_runs.rs` `mcp_8_an_agent_started_through_facade_mcp_gets_its_creator_s_environment`; `framework/crates/daemon/src/access/mcp/mod.rs` `start_agent_checks_folder_and_worktree_before_dispatch`; `framework/crates/daemon/src/access/mcp/agent_tools.rs` `a_start_failure_names_the_folder_of_its_kept_worktree` | implemented |
| MCP-9 | WHEN `list_agents` runs, THE daemon MUST wake the reachable machines and answer within the call's 10 seconds with the rows that answered, keeping time to list their CLIs. WHEN discovery uses Unix login defaults, THE executing daemon MUST share its first login read and refresh those defaults on later lookups as described in the Details entry for MCP-9. THE daemon MUST check executable availability for each listing. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `list`, `ROSTER_MARGIN`; `framework/crates/daemon/src/access/mcp/daemon_calls.rs` `CALL_TIMEOUT`; `framework/crates/daemon/src/control/launch/login_inventory.rs` `LoginInventory::context` | `framework/tests/tests/mcp.rs` `mcp_9_mcp_cli_names_match_the_managed_and_guest_default_start_contexts`, `mcp_9_mcp_discovery_checks_executables_on_each_listing`, `mcp_9_mcp_remote_cli_lookup_preserves_the_roster_when_settings_fail` | implemented |
| MCP-10 | WHEN `stop_agent` is accepted, THE tool MUST return `data.outcome: "accepted"`. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `stop` | `framework/tests/tests/mcp.rs` `mcp_10_a_stop_reports_acceptance_before_the_run_exits` | implemented |
| MCP-11 | WHEN `send_message` runs, THE tool MUST answer within 30 seconds of the relay's receipt, returning the message address once it is in the recipient's inbox, or `timeout` if nothing was sent. THE description MUST identify the parenthesized sender address as `to` and the delivered message number as `reply_to`. It MUST say to omit `reply_to` for a new conversation. | `framework/crates/daemon/src/access/mcp/message_tools.rs` `send_verified`, `sent_result`; `framework/crates/daemon/src/records/time_limits.rs` `SEND_TIMEOUT`; `framework/crates/base/src/texts/tools.json` | `framework/tests/tests/mcp.rs` `mcp_5_11_msg_1_mcp_sends_acknowledge_the_inbox_and_reject_removed_arguments`, `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records` | implemented |
| MCP-12 | IF a managed run with terminal message delivery asks `read_messages` to wait, THEN THE tool MUST answer `unsupported` without reading. WHEN a page is returned, THE daemon MUST mark its unread messages delivered. THE description MUST tell Guests to pass timeout 30 and repeat while required replies are pending, and managed agents to end their turn to wait. THE description MUST say to handle each ID once, reply using the row's `from` and `id`, and not reply to rows whose `from` is `command_line` or `facade`. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `read`, `inbox_timeout`; `framework/crates/daemon/src/access/mcp/inbox_page.rs` `project_inbox`; `framework/crates/base/src/texts/tools.json` | `framework/crates/daemon/src/access/mcp/lines.rs` `a_timed_read_is_refused_only_with_terminal_message_delivery`; `framework/tests/tests/mcp.rs` `mcp_12_a_managed_read_delivers_only_whole_inline_messages`, `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records` | implemented |
| MCP-13 | WHEN `read_screen` runs without `lines`, THE tool MUST return the last 50 lines inline, complete, also for an ended agent. | `framework/crates/daemon/src/access/mcp/verified_tools.rs` `screen` | `framework/crates/daemon/src/access/mcp/mod.rs` `read_screen_requires_an_agent_and_defaults_lines_to_fifty`; `framework/tests/tests/mcp.rs` `mcp_13_shell_15_term_12_a_long_screen_is_complete_and_inline` | implemented |
| MCP-14 | IF `type_text` holds a control character other than tab or line break, or `press_keys` holds an unknown key or more than 100, THEN THE tool MUST refuse the whole call before typing. | `framework/crates/daemon/src/access/mcp/terminal_tools.rs` `check_text`, `check_keys`, `input_failure` | `framework/tests/tests/mcp.rs` `mcp_14_term_16_press_keys_checks_normalized_batches_before_typing`; `framework/crates/base/src/protocol/key_input.rs` `the_mcp_schema_advertises_the_public_keys_and_limit` | implemented |
| MCP-15 | WHEN the client cancels a waiting call, THE server MUST answer JSON-RPC error -32800, and a send not yet taken MUST leave no message. | `framework/crates/daemon/src/access/mcp/lines.rs` `cancel`, `CANCELLED`, `call_tool` | `framework/tests/tests/mcp_relay.rs` `mcp_15_a_send_cancelled_over_a_relay_connection_leaves_no_message` | implemented |
| MCP-16 | WHILE the caller's YOLO is off, THE daemon MUST refuse targets outside its creation tree. | `framework/crates/daemon/src/network/machines.rs` `agent_caller` | `framework/tests/tests/yolo.rs` `an_agent_whose_run_has_yolo_off_reaches_only_its_creation_tree`, `a_guest_takes_yolo_from_the_settings_file_as_it_joins_for_its_reach` | implemented |
| MCP-17 | WHEN a tool reads an agent or message address, THE server MUST accept an address, a number or a name, and message numbers with or without the legacy `#`. THE inbox description MUST tell the caller which row fields to copy into `to` and `reply_to` and which sender roles take no reply. | `framework/crates/base/src/protocol/address/selector.rs` `parse_agent_address`, `parse_message_address`; `framework/crates/daemon/src/access/mcp/addresses.rs`; `framework/crates/base/src/texts/tools.json` | `framework/crates/daemon/src/access/mcp/inbox_page.rs` `message_roles_use_unique_names_then_prefixes_or_exact_ids`; `framework/tests/tests/mcp.rs` `mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records` | implemented |
| MCP-18 | WHEN the daemon refuses a call, THE tool MUST keep the daemon's reason and details and drop the candidate lists. | `framework/crates/daemon/src/access/mcp/envelope.rs` `tool_error`, `refusal` | `framework/crates/daemon/src/access/mcp/envelope.rs` `daemon_refusals_keep_their_canonical_reason_and_details` | implemented |

### Details

Facts the rules above do not state:

- **MCP-1** An external app registers the server as `{"mcpServers": {"facade": {"command": "facade-mcp"}}}`.
  `facade status` shows the launcher's path.
- **MCP-2** The server recognizes protocol versions `2025-11-25`, `2025-06-18`, `2025-03-26` and `2024-11-05`. Before it
  loads the tools, Codex shows only the first 250 characters of the first line of the managed instructions.
- **MCP-4** A relay without a credential must pass the process and session checks in SEC-25 to act for a managed run. If
  its ancestry matches a run but the session check fails, the daemon refuses the call. On a first connection, if the
  ancestry matches no listed run after the checks in START-4, the relay joins as a Guest on its first tool call
  (SEC-26).
- **MCP-5** If the call omits `arguments`, the server uses `{}`. A list or object can also arrive as JSON text. No
  schema uses `oneOf`. Errors for old argument names give the new name. In `read_screen`, `lines` replaces `last`. In
  `start_agent`, `folder` replaces both `path` and `location_id`.
- **MCP-6** The message says what went wrong, whether anything was done and what to do next.
- **MCP-7** A tool must not take a request ID from the model.
- **MCP-8** Without `folder`, a Guest's start uses the login home and the CLI's default theme.
- **MCP-9** On Unix, the first lookup that needs login defaults waits for the daemon to read them from the login shell.
  Later lookups use the cached defaults. The first lookup at least a second after a read finishes triggers a background
  refresh. After a failed read, `cli_error` reports the failure until a read succeeds.
- **MCP-12** A page holds about 8,000 characters. In a managed terminal run, a waiting `read_messages` call would
  compete with delivery to the CLI's input box.
- **MCP-17** The address of a waiting Shell request looks like `c44@devbox`.
- **MCP-18** The server omits the `agents`, `machines`, `sessions` and `available_clis` candidate lists from refusals.

## Results

Each result is a JSON object. A successful result has `status: "success"` and may include `data`. A failed result has
`status: "failure"`, `reason` and `message` and may include `data`.

| Tool | `data` on success |
| --- | --- |
| `start_agent` | `id` (the address), `name`, `folder`, `machine_id` and, when START-65 applies, `warning` |
| `list_agents` | `agents[]`: `id`, `name`, `type` (`managed` or `guest`), `state`, `cli`, `title`, `folder`, `started_at`. `machines[]`: `machine_id`, `short_id`, `name`, `selector`, `state`, `status`, and if known `build`, `last_seen`, `ssh_error`, `error`, `clis` or `cli_error` |
| `stop_agent` | `id`, `outcome` (`accepted`) |
| `send_message` | `id`, `delivery` (`waiting_in_inbox`, `typed_into_input`, `read_by_recipient` or `returned_to_request`) |
| `read_messages` | `messages[]`: `id`, `from`, `from_name`, `at`, `text`, `reply_to`; `next_cursor` |
| `read_screen` | `agent_id`, `address`, `process`, `observed_at`, `buffer`, `text`, `line_count`, `older_lines`, `trimmed` |
| `type_text`, `press_keys` | none |

| Failure reason | When it applies |
| --- | --- |
| `invalid_argument` | Missing, unknown or invalid arguments, all reported together; the request was not executed |
| `unsupported` | An unknown tool; a timed `read_messages` in a managed terminal run; a target without the capability |
| `timeout` | A `send_message` call timed out after 30 seconds without sending the message, or a timed `read_messages` call without `reply_to` found no matching message |
| `reply_timeout` | A timed `read_messages` call with `reply_to` found no matching reply; `data.id` identifies the original message |
| `not_found`, `ambiguous_reference`, `ended`, `refused`, `unavailable`, `partial_input`, `capacity_exceeded`, `configuration_invalid`, `worktree_failed`, `upgrading` | The daemon's reasons, as the [daemon API](daemon-api.md) lists them, with their details |

## Not done

- No other tools: no rename, message cancel, operation query, batch stop or worktree removal.
- No progress notifications and no `listChanged` updates.
- No MCP over the network; a remote agent is reached through its machine's daemon.

The [0.0.4 and 0.0.5 tests](../../quality/performance-records.md#replies-through-send_message-in-004-and-005) revealed
these limits on how models use the tools:

- Models sometimes replied in the terminal to a 📨 message with a reply address. The sender received no reply through
  `send_message`. We saw this with Kiro, OpenCode, Muse Code, Claude Code, Oh My Pi and Codex.
- In some turns, Devin did not load Facade Framework's tools. It replied in the terminal because `send_message` was
  unavailable.
- Given a Shell message with no reply address, Codex sometimes used "command line" as the destination of `send_message`.
  Facade Framework refused the call. In the 0.0.5 tests, Codex then replied in the terminal.
- When asked to contact two agents at once, models sometimes sent follow-up messages, usually thanks. The agents
  answered every message. Some exchanges continued for two or three rounds. In a separate run, Codex repeated a request
  twice before the agent replied.
- In the 0.0.5 tests, Codex sometimes failed to list agents. With 120 additional tools, it also failed to start an agent
  in one test.

Known limits of the server's instructions:

- If an earlier build started Copilot with the person's `--allow-all-mcp-server-instructions` option, its relay receives
  empty instructions when it initializes again after an upgrade. New Copilot runs get their instructions from a file in
  the run folder.
- The Guest instructions say to reply to messages. The `read_messages` description excludes messages from `command_line`
  (MCP-12, MCP-17). A Guest may still try to reply to a plain Shell message from `command_line`. Facade Framework
  refuses the send.
- If a managed relay without a credential initializes before the daemon can verify its session, it initially receives
  the Guest instructions (MCP-2).
- If a run starts a Copilot agent in another Facade home, the new agent keeps that run's instructions folder as well as
  its own (START-57).
- If `COPILOT_CUSTOM_INSTRUCTIONS_DIRS` is set to an empty string, the list starts with an empty entry followed by the
  run's instructions folder.
- If Facade Framework no longer recognizes an MCP connection, it refuses tool calls and tells the caller to reload the
  server. The error omits Qoder's reload command, `/mcp reload` (MCP-6).

## Change guide

- Changing a tool's arguments or result changes a published contract. Follow DAPI-41 and update this page.
- Tool handlers are in `framework/crates/daemon/src/access/mcp/`. Server instructions are in
  `framework/crates/base/src/texts/instructions.rs`.
- `framework/tests/golden/mcp-responses.json` and `mcp-guest-responses.json` record each tool's answers. Run the `mcp*`
  and `guests` scenarios and the `mcp` unit tests of `facade-daemon`.
