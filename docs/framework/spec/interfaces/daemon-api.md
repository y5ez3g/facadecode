# Daemon API

The daemon API uses JSON-RPC 2.0. The Shell and editor extensions such as Facade Extension are clients. Daemons on other
machines connect over SSH. The MCP relay uses the API after [its own handshake](../../islands/relay.md#with-the-daemon).
This page covers the handshake, operations, watches, terminal views, machine sessions, errors and takeovers by newer
builds.

Read this page before you change the protocol or write a client. See [daemon API types](daemon-api-types.md) for type
definitions and [keeper API](keeper-api.md) for the protocol between daemon and keeper. The machine-readable contract is
in [`protocol.schema.json`](../../../../framework/protocol/protocol.schema.json) and the TypeScript definitions in
[`protocol.ts`](../../../../framework/protocol/protocol.ts).

## Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| DAPI-1 | THE daemon MUST listen on the socket or pipe named by the home key (DAPI-2). | `framework/crates/base/src/platform/paths/mod.rs` `daemon_socket_for` | `framework/tests/tests/guests.rs` `the_installed_shell_and_relay_select_their_own_facade_home` | implemented |
| DAPI-2 | THE home key MUST be the first five bytes of SHA-256 of the home path's UTF-8 (invalid bytes as U+FFFD), as ten lowercase hex digits. | `framework/crates/base/src/platform/paths/mod.rs` `home_key` | `framework/tests/tests/guests.rs` `an_installed_relay_reaches_an_existing_home_with_repeated_separators` | implemented |
| DAPI-3 | Retired. See SEC-14 and SEC-15. | | | retired |
| DAPI-4 | Retired. See LIFE-38 and LIFE-39. | | | retired |
| DAPI-5 | IF a request line exceeds 64 MiB with its newline, THEN THE daemon MUST answer `capacity_exceeded` with a null ID and close the connection. | `framework/crates/base/src/platform/terminal_lines/mod.rs` `MAX_LINE_BYTES` | `framework/tests/tests/protocol.rs` `malformed_requests_get_json_rpc_errors_and_oversized_lines_close_connection` | implemented |
| DAPI-6 | WHEN a request carries an ID, THE daemon MUST answer once with that ID and exactly one of `result` or `error`; THE daemon MUST NOT answer a notification. WHEN a stop has a complete admission result, THE daemon MUST send one `stop_accepted` notice for the outstanding call. | `framework/crates/base/src/protocol/api_v1/frame.rs` `parse_request`; `framework/crates/daemon/src/access/server/connection.rs` `request`; `framework/crates/daemon/src/network/session.rs` | `framework/tests/tests/protocol.rs` `calls_return_only_the_correlated_result_or_error`; `framework/crates/daemon/src/network/session.rs` `dapi_6_stop_progress_only_reaches_its_outstanding_call` | implemented |
| DAPI-7 | WHEN a client sends `hello`, THE daemon MUST select the highest common API version, answer `invalid_argument` for a malformed offer and `protocol_incompatible` with `supported_api_versions` for a disjoint one; THE client MUST refuse a selection outside its offer. | `framework/crates/base/src/protocol/api_v1/versions.rs` `highest_common`; `framework/crates/daemon/src/access/server/connection.rs` `hello` | `framework/tests/tests/protocol.rs` `hello_selects_api_version_and_advertises_the_session_catalog`; `framework/crates/base/tests/daemon_client.rs` `api_v1_client_refuses_a_selected_version_outside_its_offer` | implemented |
| DAPI-8 | WHEN `hello` succeeds, THE daemon MUST list the operations and topics of the client kind. IF a request precedes `hello` or names an unknown method, operation or topic, THEN THE daemon MUST refuse it. | `framework/crates/base/src/protocol/api_v1/daemon/registry.rs` `operation_names`, `topic_names`; `framework/crates/daemon/src/access/mod.rs` `Access::hello` | `framework/tests/tests/protocol.rs` `requests_require_hello_and_reject_unknown_methods_operations_and_topics` | implemented |
| DAPI-9 | IF arguments hold an unknown field or discriminant, THEN THE daemon MUST answer `invalid_argument` before the operation runs. | `framework/crates/base/src/protocol/api_v1/daemon/registry.rs` `decode_call` | `framework/crates/base/tests/guide_examples.rs` `forwarded_start_receipt_has_strict_references_and_size`; `framework/tests/tests/protocol.rs` `a_start_with_no_cli_or_no_terminal_size_is_an_invalid_argument` | implemented |
| DAPI-10 | Retired. See LIFE-3. | | | retired |
| DAPI-11 | Retired. See LIFE-4, LIFE-6, LIFE-7, LIFE-8 and NET-27. | | | retired |
| DAPI-12 | Retired. See SEC-1, SEC-7, SEC-8, SEC-10 and SEC-26. | | | retired |
| DAPI-13 | WHEN `agent.list` has no scope, THE daemon MUST query reachable machines in parallel and return their statuses; WHEN the scope is `local`, THE daemon MUST NOT use SSH; WHEN the named machine fails, THE call MUST fail. Shell and MCP lists omit accepted stops, `agent.inspect` shows them to Shell and MCP callers as ended by that stop, with its `stopped_by`, and the `agents` watch shows them so to every watcher until the exit; the editor's `agent.list` and `agent.inspect` keep actual run states. | `framework/crates/daemon/src/network/directory.rs` `list_scoped_agents`; `framework/crates/daemon/src/access/calls.rs` `Access::inspect`; `framework/crates/daemon/src/records/agents.rs` `Record::published`, `ended_by_stop`; `framework/crates/daemon/src/access/topics.rs` `watched_local_agents` | `framework/tests/tests/machines_sessions.rs` `dapi_13_life_11_net_7_reachable_list_and_stop_query_awake_peers_without_waking_sleeping_ones`, `dapi_13_38_cold_roster_and_local_lists_never_use_a_saved_ssh_route`; `framework/tests/tests/cli.rs` `stop_confirms_each_explicit_target_once`; `framework/tests/tests/resume.rs` `dapi_13_life_4_23_24_a_resume_right_after_a_stop_waits_for_it_and_resumes`; `framework/tests/tests/states.rs` `an_accepted_stop_shows_the_agent_ended_until_its_exit`, `status_shows_a_stop_that_settles_while_it_reads` | implemented |
| DAPI-14 | Retired. See NET-24. | | | retired |
| DAPI-15 | Retired. See NET-9, NET-10, NET-11, NET-29 and NET-34. | | | retired |
| DAPI-16 | IF the Shell names a machine in a `cli.list` or `agent.resume_list` request and the machine, once awake, does not answer within the time limit in NET-26, THEN THE daemon MUST return `unavailable`. | `framework/crates/daemon/src/access/calls.rs` `Access::cli_list_request`; `framework/crates/daemon/src/control/resume.rs` `Control::resume_candidates` | `framework/tests/tests/machines_sessions.rs` `net_26_status_lists_other_machines_when_one_session_stops_answering` | implemented |
| DAPI-17 | WHEN a managed agent's session is captured, a turn ends or the agent ends, THE daemon MUST read the native session name. WHEN the CLI accepts the first recorded submission or the agent enters Error, THE daemon MUST try once to fill a missing name. THE daemon MUST save a name only while its record still holds the same session. WHEN any caller lists, inspects or subscribes to agents, THE daemon MUST give each managed agent's `session_name` from its record without reading the CLI's files. | `framework/crates/daemon/src/control/runs.rs` `learn_session_name`, `save_session`, `take_events`, `learn_session_names`; `framework/crates/daemon/src/records/store/mod.rs` `record_session_name`; `framework/crates/daemon/src/network/directory.rs` `local_agent_records`, `agent_list_result`, `public_agent`, `agent_projection`; `framework/crates/daemon/src/access/calls.rs` `inspect` | `framework/tests/tests/resume.rs` `dapi_17_the_first_accepted_message_fills_the_name_before_the_turn_ends`, `dapi_17_entering_error_fills_the_missing_name`, `dapi_17_22_every_caller_reads_the_session_name_kept_in_the_agent_s_record`, `dapi_17_claude_and_pi_show_current_native_names_through_resume`; `framework/crates/daemon/src/network/directory.rs` `record_projections_use_one_launch_snapshot_for_every_nonempty_batch`; `framework/crates/base/src/protocol/api_v1/daemon/agents.rs` `a_released_decoder_reads_an_agent_carrying_its_session_name`; `framework/crates/facade/src/commands.rs` `inspect_shows_the_agents_process_and_launch_facts` | implemented |
| DAPI-18 | WHEN `agent.screen` runs, THE daemon MUST return up to the requested number of logical lines (1 to 2,000, default 50). THE daemon MUST read the lines as specified in TERM-11 and mark them as specified in TERM-12. | `framework/crates/screen/src/read.rs` `read`; `framework/crates/daemon/src/access/calls.rs` `read_screen_of` | `framework/crates/screen/src/read.rs` `a_read_marks_styles_and_escapes_the_screen_s_own_marks` | implemented |
| DAPI-19 | WHEN an agent enters a wait or error state on an established watch, or its holder accepts a stop of its run or settles that stop's failure, THE daemon MUST publish it at once. THE daemon MAY coalesce other state changes. WHEN a record goes, THE daemon MUST send `removed` with its cause. WHEN a remote machine becomes `synced`, THE view MUST include all its visible agent records, including ended ones. WHEN the machine view changes an agent's displayed address, THE daemon MUST publish its current address to the watch (LIFE-2). | `framework/crates/daemon/src/access/topics.rs` `watch_agent_records`, `framework/crates/daemon/src/network/remote_agents.rs` `follow_remote_agents`, `watch_remote_agents`, `framework/crates/daemon/src/records/agents.rs` `AgentHandle::accept_stop`, `AgentHandle::finish_stop` | `framework/tests/tests/states.rs` `a_wait_for_the_person_is_published_at_once`, `an_accepted_stop_shows_the_agent_ended_until_its_exit`, `framework/crates/daemon/src/control/stop.rs` `start_71_a_keeper_refusal_releases_the_previous_tools_reading`, `framework/tests/tests/machines_sessions.rs` `dapi_19_net_55_an_idle_route_syncs_active_and_ended_agent_records`, `dapi_19_agent_watches_refresh_addresses_after_a_machine_rename_or_collision` | implemented |
| DAPI-20 | WHEN `agent.start` runs, THE daemon MUST check settings, permissions, the CLI and the folder before it creates a worktree or a process. | `framework/crates/daemon/src/control/start.rs` `start_local`, `check_local_start` | `framework/tests/tests/configuration.rs` `a_start_its_settings_refuse_makes_no_worktree` | implemented |
| DAPI-21 | WHEN `agent.stop` runs, THE daemon MUST resolve each explicit reference for the stop operation. THE daemon MUST make one admission decision per distinct run and settle each distinct target once, both in first-seen order. THE daemon MUST send one complete admission notice. LIFE-11 defines the targets of a scoped stop. IF the caller stops waiting, THEN THE holder MUST continue each stop it has accepted. | `framework/crates/daemon/src/control/stop.rs` `stop`, `remove` | `framework/tests/tests/cli.rs` `stop_confirms_each_explicit_target_once`, `stop_keeps_successful_receipts_when_other_targets_fail_and_scopes_skip_guests`, `dapi_21_accepted_stops_survive_cancel_and_eof` | implemented |
| DAPI-22 | WHEN the resume list offers a saved session, THE daemon MUST give its shortest unique `session_selector` of eight characters, else its full ID; WHEN it offers an ended agent, THE daemon MUST give the `session_name` the agent's record holds, to every caller, without reading the CLI's files; WHEN `agent.resume` gets a listed `target`, THE daemon MUST resume exactly that record or session. | `framework/crates/daemon/src/control/resume.rs` `saved_candidates`, `local_resume_candidates`, `resume_environment`, `resume_agent` | `framework/tests/tests/resume.rs` `dapi_22_life_23_25_26_resume_lists_a_stopped_agent_and_reuses_its_launch_choices`, `dapi_17_22_every_caller_reads_the_session_name_kept_in_the_agent_s_record` | implemented |
| DAPI-23 | WHEN `agent.send` saves a message, THE daemon MUST return the message address assigned by the recipient's machine and MUST verify each reply target where the request enters. | `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::send`, `reply_reference`; `framework/crates/base/src/protocol/address/selector.rs` `format_message_address` | `framework/tests/tests/messages.rs` `dapi_23_msg_2_shell_17_shell_send_saves_behind_a_draft_and_waits_for_delivery_when_requested` | implemented |
| DAPI-24 | WHEN Facade Framework submits a message in a terminal, THE daemon MUST report `enter_written`. THE daemon MUST confirm delivery only under MSG-35, either from a frame read after Enter that shows the box cleared or from a new report of work if the CLI was not reporting work at Enter. | `framework/crates/kernel/src/runtime/agent/typist/posting.rs` | `framework/tests/tests/messages.rs` `dapi_24_a_send_fails_when_its_cli_keeps_the_draft_after_enter`, `dapi_24_a_message_waits_while_a_draft_holds_the_input_and_never_types_over_it` | implemented |
| DAPI-25 | WHEN `wait_for` is `inbox`, `delivery` or `result`, THE daemon MUST answer at that point and report the outcome in the call; WHEN it is absent, THE daemon MUST keep the released 30-second delivery wait and receipt replay. | `framework/crates/daemon/src/bus/delivery/mod.rs` `send_to_agent`, `deliver_message` | `framework/tests/tests/messages.rs` `dapi_25_a_result_wait_that_times_out_after_delivery_reports_both_facts` | implemented |
| DAPI-26 | WHEN a decoded send with `time_left_ms` arrives, THE daemon MUST spend that budget from receipt, including admission, and MUST cap an explicit wait at 300 seconds for a Terminal and 30 seconds for an MCP actor. Each forward MUST carry only the time left for the peer exchange, and its deadline MUST cap the receiver's send, except where MSG-55 moves a paste's deadline past it; there the forward's deadline MUST bound only how long the sender waits. | `framework/crates/daemon/src/bus/delivery/mod.rs` `admit_send`, `terminal_send_window`; `framework/crates/daemon/src/network/session.rs` `accept_forward`; `framework/crates/daemon/src/access/mcp/message_tools.rs` `send_verified` | `framework/tests/tests/messages.rs` `dapi_26_a_local_send_uses_its_budget_while_waiting_for_admission`; `framework/tests/tests/machines_messages.rs` `dapi_26_a_forwarded_send_uses_its_budget_while_waiting_for_admission` | implemented |
| DAPI-27 | WHEN a recipient replies to a waiting command address, THE holder MUST check the original request and the replying actor, return the first linked reply to the waiter, and answer later replies `ended`. | `framework/crates/daemon/src/bus/delivery/mod.rs` `send_command_reply`, `accept_command_reply`; `framework/crates/daemon/src/bus/command_replies.rs` | `framework/tests/tests/machines_versions.rs` `dapi_27_shell_command_reply_addresses_work_between_old_and_new_daemons`; `framework/crates/base/src/protocol/address/mod.rs` `command_reply_addresses_round_trip_with_or_without_the_legacy_prefix` | implemented |
| DAPI-28 | WHEN `agent.start` or `agent.send` repeats a `request_id` within an hour, THE daemon MUST answer the original outcome and MUST NOT act twice; WHEN `cancel` names a send whose paste has not started, THE daemon MUST withdraw it. | `framework/crates/daemon/src/request.rs` `check_request_id`; `framework/crates/daemon/src/control/start.rs` `started_before`; `framework/crates/daemon/src/records/time_limits.rs` `REQUEST_HOUR`; `framework/crates/daemon/src/bus/delivery/mod.rs` `repeat_send`; `framework/crates/daemon/src/bus/messages/mod.rs` `Deliveries::keep` | `framework/tests/tests/reliability.rs` `a_request_id_of_1_to_200_characters_is_taken_and_any_other_refused`, `a_send_repeated_by_its_request_id_answers_its_message_and_types_it_once`; `framework/tests/tests/messages.rs` `dapi_28_an_explicit_send_cancelled_before_paste_keeps_its_assigned_reference`; `framework/crates/daemon/src/bus/messages/mod.rs` `a_repeated_request_gets_the_same_result_and_what_facade_saw` | implemented |
| DAPI-29 | Retired. See LIFE-31. | | | retired |
| DAPI-30 | Retired. See SEC-16 and SEC-17. | | | retired |
| DAPI-31 | WHEN `agent.type` carries a sequence, THE daemon MUST check the whole batch against the 1 MiB input limit and key limits and admit it once, ahead of later input. | `framework/crates/base/src/protocol/key_input.rs` `MAX_INPUT_BYTES`; `framework/crates/daemon/src/access/calls.rs` `type_into_agent` | `framework/tests/tests/input.rs` `mixed_typing_keeps_all_five_steps_ahead_of_following_input`, `one_typed_call_carries_at_most_1_mib`, `raw_keys_sent_after_text_follow_its_enter` | implemented |
| DAPI-32 | WHEN `attach.shell` is the first operation after a Terminal hello, THE daemon MUST dedicate the connection to that view, send final output before `exit` and close after at most one second of drain; IF the connection already carried another operation, THEN THE daemon MUST refuse the watch. | `framework/crates/daemon/src/access/topics.rs` `start_shell_watch`; `framework/crates/daemon/src/access/server/connection.rs` `check_shell_call`, `supervise_shell_exit` | `framework/tests/tests/lifecycle.rs` `unread_dedicated_shell_attach_closes_and_allows_natural_idle_exit` | implemented |
| DAPI-33 | WHEN a remote subscription is lost, THE daemon MUST send `watch_ended`. | `framework/crates/daemon/src/access/topics.rs` `Access::watch_remote_screen`; `framework/crates/daemon/src/access/server/connection.rs` `forward` | `framework/tests/tests/machines_agents.rs` `dapi_33_term_25_a_forwarded_attach_maps_live_peer_changes_and_watch_end` | implemented |
| DAPI-34 | IF a call with an ID cannot fit the connection's 16 calls, its 8 MiB outbox or the agent's 1 MiB input budget, THEN THE daemon MUST answer `capacity_exceeded`; WHEN a view falls behind 1 MiB, THE daemon MUST send a full redraw. | `framework/crates/daemon/src/access/server/connection.rs` `MAX_CALLS_IN_FLIGHT`; `framework/crates/daemon/src/access/server/outbox.rs` `MAX_OUTBOX_BYTES`; `framework/crates/daemon/src/access/server/lanes.rs` `MAX_LANE_BYTES`; `framework/crates/kernel/src/runtime/agent/viewers.rs` `MAX_VIEWER_OUTPUT_BYTES` | `framework/tests/tests/protocol.rs` `unread_responses_backpressure_the_connection`; `framework/tests/tests/input.rs` `input_limit_rejects_overflow_and_recovers_after_drain` | implemented |
| DAPI-35 | WHEN two daemons open a machine session, EACH MUST introduce its machine ID and boot ID and MUST acknowledge the initial `advertise` before routing over it. | `framework/crates/daemon/src/network/wire.rs` `introduce`; `framework/crates/daemon/src/access/mod.rs` `machine_hello` | `framework/tests/tests/machines_routes.rs` `dapi_35_sec_39_initial_and_live_machine_advertisements_route_exact_calls` | implemented |
| DAPI-36 | WHEN a daemon receives `forward`, IT MUST check the next machine and the remaining time budget and decode the inner call with its own registry. | `framework/crates/daemon/src/network/directory.rs` `Network::forward`; `framework/crates/daemon/src/access/server/connection.rs` `forward` | `framework/crates/base/tests/guide_examples.rs` `flattened_forward_rejects_unevaluated_fields`; `framework/tests/tests/machines_versions.rs` `dapi_36_net_9_10_ovr_7_a_start_through_another_machine_installs_nothing_behind_it` | implemented |
| DAPI-37 | WHEN `machine.connect` names or implies an expected machine ID, THE daemon MUST refuse a different verified peer; WHEN the mode is saved, THE daemon MUST commit the normalized SSH arguments before `connected`. | `framework/crates/daemon/src/network/machines.rs` `machine_connect_plan`, `checked_ssh_args`; `framework/crates/facade/src/machine/connection.rs` `serve_stdio` | `framework/crates/daemon/src/records/store/machines.rs` `a_saved_connection_changes_only_with_the_expected_machine_id`; `framework/tests/tests/machines_add.rs` `dapi_37_machine_serve_passes_only_machine_hello_to_the_daemon` | implemented |
| DAPI-38 | WHEN `machine.list` runs, THE daemon MUST use its local machine table to answer the request and MUST NOT use SSH for that request. | `framework/crates/daemon/src/network/machines.rs` `Network::machine_roster`; `framework/crates/daemon/src/access/calls.rs` `Access::run_api_call` | `framework/tests/tests/cli.rs` `machine_list_and_remove_on_a_lone_machine`; `framework/tests/tests/machines_sessions.rs` `dapi_13_38_cold_roster_and_local_lists_never_use_a_saved_ssh_route` | implemented |
| DAPI-39 | WHEN a request fails, THE daemon MUST answer `{code, message, data: {reason, details?}}` with code -32700, -32600, -32601, -32602 or -32000. | `framework/crates/base/src/model/error.rs` `ErrorBody` | `framework/tests/tests/protocol.rs` `malformed_requests_get_json_rpc_errors_and_oversized_lines_close_connection` | implemented |
| DAPI-40 | WHEN an authorized send fails after its message was assigned, THE daemon MUST include `message_ref` and, where confirmed, `delivered_via` and `message_address`; WHEN a route fails, THE daemon MUST say whether the operation ran. | `framework/crates/daemon/src/bus/mod.rs` `report_send_failure`; `framework/crates/daemon/src/network/wire.rs` `unavailable` | `framework/tests/tests/messages.rs` `dapi_40_a_result_wait_interrupted_after_delivery_reports_both_facts`; `framework/tests/tests/machines_agents.rs` `dapi_40_net_21_raw_input_on_a_cut_peer_link_reports_unknown_and_arrives_once` | implemented |
| DAPI-41 | WHEN a change breaks the published contract of an operation, topic, field, default, permission or effect, THE change MUST take a new API version of that endpoint, and the replaced version MUST keep working for at least three months. | `framework/crates/base/src/protocol/api_v1/daemon/mod.rs` `SUPPORTED_API_VERSIONS` | none | decided |
| DAPI-42 | WHEN `daemon.upgrade` runs, THE daemon MUST refuse the takeover without a common daemon version, or, WHILE the keeper holds agents, without the keeper's selected version, and MUST leave the services as they were. | `framework/crates/daemon/src/records/lifecycle/takeover.rs` `prepare_takeover`, `take_over` | `framework/tests/tests/takeover.rs` `dapi_42_v1_takeover_refuses_disjoint_daemon_and_keeper_sets_before_installing`, `dapi_42_closing_notification_names_the_live_replacement_and_acknowledgement_releases_the_stream` | implemented |
| DAPI-43 | Retired. See LIFE-42. | | | retired |
| DAPI-44 | Retired. See NET-48 and NET-49. | | | retired |

### Details

Facts the rules above do not state:

- **DAPI-1** On Unix the socket is `/tmp/facade-framework-<uid>/daemon-<key>.sock`. On Windows the pipe is
  `\\.\pipe\facade-framework-daemon-<key>`.
- **DAPI-6** Request IDs are unsigned 64-bit integers, unique among outstanding requests on the connection.
  `start_queued` and `stop_accepted` identify the original call in `params.id`. `start_queued` also reports the
  destination's concurrent launch limit (START-63). Between machines, each report is a request with its own ID. The peer
  returns an empty result or, if it does not recognize the request, `method_not_found`. The original call still
  completes.
- **DAPI-7** The selected version holds for the whole connection.
- **DAPI-8** In the Audience column, `terminal` means the Shell and `ide` means an editor. `MCP actor` means an agent or
  Guest calling a tool through the relay. `machine forward` means a call forwarded by another daemon.
- **DAPI-9** `args` is always an object. Use `{}` for no arguments. Clients ignore unknown output fields and event
  kinds.
- **DAPI-13** `machines[].status` reports the outcome of this query on each machine. `machines[].state` describes the
  connection to that machine. An editor uses actual run states to restore its Pins.
- **DAPI-19** A remote machine can remain `pending` until its first snapshot arrives (NET-55). An agent's name and
  address can change, so clients keep exact references for Pins and use them to reconnect views.
- **DAPI-20** `worktree` names the new branch (LIFE-34). `folder_is_default` means the caller did not choose a folder,
  so a remote machine uses its own default. The daemon replies once it records the launch. If the creator supplied a
  first prompt, the daemon reserves a result number in case delivery fails.
- **DAPI-21** The admission notice reports `accepted`, `failed` or `skipped` for each target and, for a scoped stop, the
  outcome on each machine. The notice shows the agent at admission. The final response shows the same run when the stop
  succeeds or fails. If another machine sends only a final response, the notice uses its outcomes and reports `accepted`
  for a confirmed exit. `agent.remove` keeps the agent's record if the stop fails.
- **DAPI-22** Setting `folder_scope` to `all` includes ended agents from every folder without adding saved sessions from
  other folders.
- **DAPI-23** `reply_to` takes `m42`, `m42@devbox`, an exact reference or the legacy `#m42`.
- **DAPI-25** For `wait_for`, `inbox` waits until the message is saved, `delivery` until the terminal submits it or the
  Guest reads it, and `result` until the recipient's first linked reply arrives.
- **DAPI-26** For an MCP tool call, the time budget starts when the relay first reads the request.
- **DAPI-27** To reply to a waiting command, set `to` to its address, such as `c42@devbox`, and `reply_to` to the
  original message number. A send to that address always counts as a command reply, even if an agent has that name.
- **DAPI-28** A `request_id` contains 1 to 200 Unicode code points. A repeat must have the same sender and, for a send,
  the same recipient. The Shell and editors on one machine count as one sender. The daemon ignores other arguments when
  matching requests. A valid `cancel` names a call on the same connection and returns `{}`. The original call's response
  gives its outcome.
- **DAPI-31** For raw input, identify the agent by exact reference and encode the bytes as padded Base64. The 1 MiB
  limit counts every byte sent to the terminal, including paste markers.
- **DAPI-32** A dedicated connection for `attach.shell` keeps a stalled terminal from delaying other calls. View
  operations on that connection are limited to raw input for the target agent, `attach.resize` and `unwatch`. If `hello`
  omits `attach.shell`, use `attach`. With `allow_ended` and an exact reference, either topic can return an ended
  agent's final screen.
- **DAPI-34** If a line exceeds the outbox capacity, the daemon sends it alone once the queue is empty. Input without an
  ID waits for space instead of failing.
- **DAPI-35** `foreground: true` in a machine's `hello` marks a foreground connection. After the first `advertise`,
  route updates are notifications.
- **DAPI-36** A notice or start result for an agent on another machine travels in an `internal.deliver_*` call. The
  recipient must belong to the receiving machine. The agent or message the call concerns must belong to the sending
  machine. A forwarded `attach` also returns `view` to the client's daemon for `internal.attach_resize`. The client
  receives only `watch` and `snapshot`.
- **DAPI-37** `facade machine add` saves a connection. `facade machine connect` opens a temporary one. Only saved
  connections can specify an expected machine ID. If the caller omits it, the daemon uses the ID saved for the same SSH
  arguments and remote home. If no such connection exists, it saves the ID the peer proves.
- **DAPI-38** `ssh_interaction.command` gives the repair command without the saved SSH arguments.
- **DAPI-39** `-32700` indicates a parse error, `-32600` an invalid request, `-32601` an unknown method, `-32602`
  invalid arguments or an unknown operation, and `-32000` any other failure. Clients act on reasons they recognize and
  display the error message for all others.
- **DAPI-40** `details.execution` is either `not_executed` or `outcome_unknown`. After `outcome_unknown`, check the
  current state before retrying. Retry a start or send only with its original `request_id`.
- **DAPI-41** The daemon API and the keeper API have versions of their own. A field added within a version is optional.
- **DAPI-42** During takeover, a client has 200 ms to reply to `closing` with its own `closing` notification. It then
  reconnects and restarts its watches. The keeper keeps the CLIs running and their terminals open.

## Views

To display a view from `attach` or `attach.shell`, start with the snapshot and apply changes in order.

- Set the terminal parser's size to the snapshot's `size` before processing `redraw`. Feed `output` and `redraw` bytes
  to the same parser in arrival order. A `redraw` replaces the visible screen and can change its size.
- Where the snapshot has `narrow_selector`, a parser of your own counts columns as TERM-45 says, or its rows drift from
  the daemon's.
- Set the view's size in `watch` and update it with `attach.resize`.
- Set `report_activity` to receive the `working` flag and its changes.
- Start a new watch to get a fresh snapshot. After reconnecting, display the new snapshot before sending input (TERM-8).
- Only an editor can set the terminal's `colors` through `attach.resize`. The daemon uses those colors to answer the
  CLI's color queries (TERM-39).

## API versions

<!-- generated: versions -->

| API | Versions this build supports |
|---|---|
| Daemon API | `[1]` |
| Keeper API | `[1]` |

<!-- end generated: versions -->

## Methods

<!-- generated: methods -->

| Name | Description |
|---|---|
| `hello` | Negotiate a daemon API version and discover this connection's operations and topics. |
| `call` | Invoke a registered operation. Raw agent.type and attach.resize also accept notifications. |
| `watch` | Subscribe to a registered topic and return a connection-local watch ID and snapshot. |
| `unwatch` | Release a watch and acknowledge the request. |
| `cancel` | Request cancellation of an agent.send before the paste starts or end an agent.stop wait. |
| `changed` | Deliver a change to a watch. |
| `start_queued` | Report that a pending start or resume is waiting for a slot. |
| `stop_accepted` | Report the complete admission result of an outstanding stop. |
| `watch_ended` | Report that a watch lost its subscription. |
| `closing` | Announce a replacement build, or acknowledge the announcement with empty params. |
| `advertise` | Exchange machine routing information on an authenticated peer connection. |
| `forward` | Route a registered call or watch on an authenticated machine connection. |
| `machine.sleeping` | Report an authenticated peer's idle exit. |
| `connected` | Confirm an authorized foreground machine handoff. |
| `connect_failed` | Report a foreground machine handoff failure. |

<!-- end generated: methods -->

## Topics

Use `watch` to subscribe to any topic below. Types link to [daemon API types](daemon-api-types.md).

<!-- generated: topics -->

| Name | Arguments | Snapshot | Change | Audience | Description |
|---|---|---|---|---|---|
| `agents` | [`NoArgs`](daemon-api-types.md#noargs) | [`AgentsSnapshot`](daemon-api-types.md#agentssnapshot) | [`AgentsChange`](daemon-api-types.md#agentschange) | terminal, ide, MCP actor, machine forward | Watch visible agent records. |
| `machines` | [`NoArgs`](daemon-api-types.md#noargs) | `MachineInfo[]` | [`MachinesChange`](daemon-api-types.md#machineschange) | terminal, ide, MCP actor | Watch the local machine roster. |
| `attach` | [`AttachArgs`](daemon-api-types.md#attachargs) | [`ScreenSnapshot`](daemon-api-types.md#screensnapshot) | [`ScreenChange`](daemon-api-types.md#screenchange) | terminal, ide, machine forward | Watch an agent's live or final terminal screen. |
| `attach.shell` | [`AttachArgs`](daemon-api-types.md#attachargs) | [`ScreenSnapshot`](daemon-api-types.md#screensnapshot) | [`ScreenChange`](daemon-api-types.md#screenchange) | terminal | Watch an agent's terminal screen on a dedicated Shell connection. |

<!-- end generated: topics -->

## Operations

To use `call`, set `op` to the operation name and `args` to its arguments. Machine `scope` defaults to this machine
except for `agent.list`, which queries reachable machines (DAPI-13). `machine.remove` has a
[separate removal scope](daemon-api-types.md#machineremoveargs).

<!-- generated: operations -->

| Name | Arguments | Result | Audience | Description |
|---|---|---|---|---|
| `agent.list` | [`AgentListArgs`](daemon-api-types.md#agentlistargs) | [`AgentListResult`](daemon-api-types.md#agentlistresult) | terminal, ide, MCP actor | List active agents and Guests. |
| `agent.start` | [`StartArgs`](daemon-api-types.md#startargs) | [`StartResult`](daemon-api-types.md#startresult) | terminal, ide, MCP actor, machine forward | Start an agent. |
| `agent.stop` | [`StopArgs`](daemon-api-types.md#stopargs) | [`BatchStopResult`](daemon-api-types.md#batchstopresult) | terminal, ide, MCP actor, machine forward | Stop selected agents and report each outcome. |
| `agent.resume_list` | [`ResumeListArgs`](daemon-api-types.md#resumelistargs) | [`ResumeListResult`](daemon-api-types.md#resumelistresult) | terminal, ide, machine forward | Find agents and sessions that can be resumed. |
| `agent.resume` | [`ResumeArgs`](daemon-api-types.md#resumeargs) | [`ResumeResult`](daemon-api-types.md#resumeresult) | terminal, ide, machine forward | Resume an agent or a saved CLI session. |
| `agent.inspect` | [`AgentTargetArgs`](daemon-api-types.md#agenttargetargs) | [`InspectResult`](daemon-api-types.md#inspectresult) | terminal, ide, MCP actor, machine forward | Read an agent's status and attachments. |
| `agent.screen` | [`ScreenArgs`](daemon-api-types.md#screenargs) | [`ScreenText`](daemon-api-types.md#screentext) | terminal, ide, MCP actor, machine forward | Read logical lines from an agent's screen. |
| `agent.type` | [`AgentTypeArgs`](daemon-api-types.md#agenttypeargs) | [`TypeResult`](daemon-api-types.md#typeresult) | terminal, ide, MCP actor, machine forward | Send terminal input to an agent. |
| `agent.send` | [`SendArgs`](daemon-api-types.md#sendargs) | [`SendResult`](daemon-api-types.md#sendresult) | terminal, ide, MCP actor, machine forward | Send a message and report delivery. |
| `agent.remove` | [`AgentTargetArgs`](daemon-api-types.md#agenttargetargs) | [`RemoveResult`](daemon-api-types.md#removeresult) | terminal, ide, MCP actor, machine forward | Stop an agent and remove its records. |
| `agent.rename` | [`RenameArgs`](daemon-api-types.md#renameargs) | [`RenameResult`](daemon-api-types.md#renameresult) | terminal, ide, MCP actor, machine forward | Change an agent's name. |
| `attach.resize` | [`AttachResizeArgs`](daemon-api-types.md#attachresizeargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | terminal, ide | Set the capacity of an attached view. |
| `cli.list` | [`CliListArgs`](daemon-api-types.md#clilistargs) | [`CliListResult`](daemon-api-types.md#clilistresult) | terminal, ide, MCP actor, machine forward | List CLIs available on a machine. |
| `location.list` | [`LocationListArgs`](daemon-api-types.md#locationlistargs) | [`LocationListResult`](daemon-api-types.md#locationlistresult) | terminal, ide, MCP actor, machine forward | List working locations on a machine. |
| `machine.list` | [`NoArgs`](daemon-api-types.md#noargs) | [`MachineListResult`](daemon-api-types.md#machinelistresult) | terminal, ide, MCP actor | Read the local roster of known machines. |
| `machine.connect` | [`MachineConnectArgs`](daemon-api-types.md#machineconnectargs) | [`MachineConnectResult`](daemon-api-types.md#machineconnectresult) | terminal | Authorize a foreground machine connection. |
| `machine.remove` | [`MachineRemoveArgs`](daemon-api-types.md#machineremoveargs) | [`MachineRemoveResult`](daemon-api-types.md#machineremoveresult) | terminal, ide | Remove a saved connection. |
| `machine.rename` | [`MachineRenameArgs`](daemon-api-types.md#machinerenameargs) | [`MachineRenameResult`](daemon-api-types.md#machinerenameresult) | terminal, ide, machine forward | Change the name of a machine. |
| `daemon.status` | [`StatusArgs`](daemon-api-types.md#statusargs) | [`StatusResult`](daemon-api-types.md#statusresult) | terminal, ide, machine forward | Read a daemon's status. |
| `daemon.log` | [`LogArgs`](daemon-api-types.md#logargs) | [`LogResult`](daemon-api-types.md#logresult) | terminal, ide | Read the last lines of the local daemon log. |
| `daemon.upgrade` | [`DaemonUpgradeArgs`](daemon-api-types.md#daemonupgradeargs) | [`DaemonUpgradeResult`](daemon-api-types.md#daemonupgraderesult) | terminal | Arrange for a compatible build to take over. |
| `internal.agent_records` | [`InternalAgentRecordsArgs`](daemon-api-types.md#internalagentrecordsargs) | `AgentLookupCandidate[]` | machine forward | Read visible agent records at their holder. |
| `internal.resume_records` | [`NoArgs`](daemon-api-types.md#noargs) | `ResumeCandidate[]` | machine forward | Read the holder's resumable agent records. |
| `internal.ensure_route` | [`InternalEnsureRouteArgs`](daemon-api-types.md#internalensurerouteargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Open saved connections along a machine route. |
| `internal.attach_resize` | [`InternalAttachResizeArgs`](daemon-api-types.md#internalattachresizeargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Set the capacity of a forwarded view at its holder. |
| `internal.deliver_start_result` | [`InternalDeliverStartResultArgs`](daemon-api-types.md#internaldeliverstartresultargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Deliver a start receipt to its recipient. |
| `internal.deliver_wait_notice` | [`InternalDeliverWaitNoticeArgs`](daemon-api-types.md#internaldeliverwaitnoticeargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Deliver a wait notice to its recipient. |
| `internal.deliver_notice` | [`InternalDeliverNoticeArgs`](daemon-api-types.md#internaldelivernoticeargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Deliver an error, exit, or failed-send notice to its recipient. |
| `internal.command_reply` | [`CommandReplyArgs`](daemon-api-types.md#commandreplyargs) | [`EmptyResult`](daemon-api-types.md#emptyresult) | machine forward | Return a reply to the daemon waiting for it. |

<!-- end generated: operations -->

## Error reasons

<!-- generated: reasons -->

| Reason | When |
|---|---|
| `invalid_argument` | A malformed request or invalid parameters. Details may include available_clis. |
| `not_found` | No matching record. Details may include agents, record_removal (expired or removed), program_not_on_path (a start's program and, where PATH came from the login shell, what to change), `unreached` set to `not_installed` where a request that only wakes found no Facade Framework on a machine and installed nothing, and, for a name or number alone, the machines it could not search. |
| `session_not_found` | No matching saved session. Details may include sessions. |
| `ambiguous_reference` | Several objects match. Details may include candidates, agents, machines or sessions. |
| `ended` | The agent ended. Details may include agents. |
| `partial_input` | Some terminal input was written. Details give text_written and optional enter_written, or keys_sent. |
| `unavailable` | The operation or route is unavailable. Details can describe the execution state and affected targets, and `unreached` says why a machine that is not connected could not be reached: `no_saved_connection` or `saved_hop`. The optional `agents: AgentLabel[]` lists only agents already resolved and authorized. |
| `protocol_incompatible` | No usable API version. Details include supported_api_versions and may include offered_api_versions and agents. |
| `machine_id_conflict` | The same machine ID is in use at different paths. Details give machine_id and paths. |
| `machine_id_mismatch` | The authenticated machine ID differs from the expected one. Details give both IDs. |
| `ssh_interaction_required` | SSH needs an interactive repair. The local person receives the message and the repair command's name. An agent receives the fixed cause (SEC-13). |
| `capacity_exceeded` | The line or a connection budget was exceeded. |
| `internal` | The daemon encountered an internal error. |
| `refused` | The operation was refused. Details may include a settings entry and `agents: AgentLabel[]` for agents already resolved and authorized. Denials outside the caller's creation tree omit agent labels. |
| `configuration_invalid` | The settings are invalid. Details may name an entry. |
| `cancelled` | The send was cancelled before paste started. |
| `worktree_failed` | Worktree creation failed. Details may identify the surviving branch or path under kept. |
| `upgrading` | The daemon is handing over and did not begin the operation. |
| `unsupported` | The target or parameter lacks a required capability. Details may include agents. |

<!-- end generated: reasons -->

## Examples

The Shell lists local agents (`facade list --local`).

```jsonl daemon-local
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"api_versions":[1],"build":"1.0.0+example","kind":"terminal"}}
{"jsonrpc":"2.0","id":1,"result":{"api_version":1,"build":"1.0.0+example","machine_id":"11111111-1111-4111-8111-111111111111","pid":4321,"agent_count":1,"ops":["agent.list","agent.start","agent.stop","agent.resume_list","agent.resume","agent.inspect","agent.screen","agent.type","agent.send","agent.remove","agent.rename","attach.resize","cli.list","location.list","machine.list","machine.connect","machine.remove","machine.rename","daemon.status","daemon.log","daemon.upgrade"],"topics":["agents","machines","attach","attach.shell"],"keeper":{"pid":4320,"build":"1.0.0+example"}}}
{"jsonrpc":"2.0","id":2,"method":"call","params":{"op":"agent.list","args":{"scope":{"kind":"local"}}}}
{"jsonrpc":"2.0","id":2,"result":{"agents":[],"machines":[{"machine_id":"11111111-1111-4111-8111-111111111111","short_id":"11111111","name":"laptop","selector":"laptop","state":"online","status":"answered"}]}}
```

An editor watches for changes to the agent list.

```jsonl daemon-local
{"jsonrpc":"2.0","id":15,"method":"watch","params":{"topic":"agents","args":{}}}
{"jsonrpc":"2.0","id":15,"result":{"watch":2,"snapshot":{"agents":[],"machines":[]}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":2,"change":{"kind":"machine_state","machine":{"machine_id":"22222222-2222-4222-8222-222222222222","state":"synced","agents":[]}}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":2,"change":{"kind":"removed","machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2","cause":"removed"}}}
```

A client asks to stop two agents. One target does not exist.

```jsonl daemon-local
{"jsonrpc":"2.0","id":50,"method":"call","params":{"op":"agent.stop","args":{"selection":{"kind":"targets","targets":["a2@devbox","missing"]}}}}
{"jsonrpc":"2.0","method":"stop_accepted","params":{"id":50,"result":{"items":[{"target":"a2@devbox","agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"idle","resumable":true},"status":"accepted"},{"target":"missing","status":"failed","error":{"code":-32000,"message":"No agent or guest matches \"missing\".","data":{"reason":"not_found"}}}]}}}
{"jsonrpc":"2.0","id":50,"result":{"items":[{"target":"a2@devbox","agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"ended","resumable":true},"status":"stopped","exit":{"signal":"SIGHUP","at":"2026-11-20T17:03:00.000Z"}},{"target":"missing","status":"failed","error":{"code":-32000,"message":"No agent or guest matches \"missing\".","data":{"reason":"not_found"}}}]}}
```

The Shell sends a message and waits for a reply (`facade send -r`).

```jsonl daemon-local
{"jsonrpc":"2.0","id":20,"method":"call","params":{"op":"agent.send","args":{"to":"a2","text":"Run the checks and reply.","wait_for":"result","request_id":"send-20","time_left_ms":29900}}}
{"jsonrpc":"2.0","id":20,"result":{"id":"m42@devbox","message":{"message_id":"m42","message_ref":{"machine_id":"11111111-1111-4111-8111-111111111111","message_id":"m42"},"from":"command_line","from_name":"command line","to":"a2","text":"Run the checks and reply.","at":"2026-11-20T17:00:00.000Z","delivery":{"status":"success","text_written":"full","enter_written":true,"delivered_via":"terminal"}},"reply":{"reference":{"machine_id":"11111111-1111-4111-8111-111111111111","message_id":"m43"},"text":"Checks passed.\n"}}}
```

A relay sends `hello` and later acknowledges `closing` when a newer build takes over.

```jsonl relay
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"relay":1,"args":["--guest","codex"],"env":{},"cwd":null,"reconnect":false}}
{"jsonrpc":"2.0","id":1,"result":{"relay":1}}
{"jsonrpc":"2.0","method":"closing","params":{"build":"1.0.1+example"}}
{"jsonrpc":"2.0","method":"closing","params":{}}
```

The Shell sends text and a key in one sequence (`facade type a2 "hello" -k Enter`).

```jsonl daemon-local
{"jsonrpc":"2.0","id":21,"method":"call","params":{"op":"agent.type","args":{"target":"a2","input":{"kind":"sequence","steps":[{"kind":"text","text":"hello"},{"kind":"key","key":"Enter"}]}}}}
{"jsonrpc":"2.0","id":21,"result":{}}
```

The Shell attaches over a dedicated connection and receives the final output before the `exit` event.

```jsonl daemon-local
{"jsonrpc":"2.0","id":44,"method":"watch","params":{"topic":"attach.shell","args":{"target":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a2"}}}}
{"jsonrpc":"2.0","id":44,"result":{"watch":8,"snapshot":{"reference":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a2"},"address":"a2","size":{"cols":100,"rows":30},"redraw":"G1sySg=="}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":8,"change":{"kind":"output","data":"ZG9uZQ=="}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":8,"change":{"kind":"exit","exit":{"code":0,"at":"2026-11-20T17:01:00.000Z"},"exit_status":0}}}
```

An editor attaches to a remote agent, sends input, resizes the terminal and closes the view.

```jsonl daemon-local
{"jsonrpc":"2.0","id":40,"method":"watch","params":{"topic":"attach","args":{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"viewer":"editor","size":{"cols":120,"rows":40}}}}
{"jsonrpc":"2.0","id":40,"result":{"watch":7,"snapshot":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","name":"Nova","size":{"cols":80,"rows":24},"redraw":"G1sySg==","process":"running"}}}
{"jsonrpc":"2.0","method":"call","params":{"op":"agent.type","args":{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"input":{"kind":"raw","raw":"aGk="}}}}
{"jsonrpc":"2.0","method":"call","params":{"op":"attach.resize","args":{"watch":7,"size":{"cols":100,"rows":30}}}}
{"jsonrpc":"2.0","method":"changed","params":{"watch":7,"change":{"kind":"redraw","size":{"cols":100,"rows":30},"data":"G1sySmhp"}}}
{"jsonrpc":"2.0","id":42,"method":"unwatch","params":{"watch":7}}
{"jsonrpc":"2.0","id":42,"result":{}}
```

Two machines open a session, exchange routes and forward a resize request. Only older daemons send the final
`machine.sleeping` notification (NET-22).

```jsonl daemon-machine
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"api_versions":[1],"build":"1.0.0+example","kind":"machine","machine":{"machine_id":"11111111-1111-4111-8111-111111111111","boot_id":"33333333-3333-4333-8333-333333333333","name":"laptop"}}}
{"jsonrpc":"2.0","id":1,"result":{"api_version":1,"build":"1.0.1+example","machine_id":"22222222-2222-4222-8222-222222222222","pid":4322,"agent_count":1,"ops":["agent.start","agent.stop","agent.resume_list","agent.resume","agent.inspect","agent.screen","agent.type","agent.send","agent.remove","agent.rename","cli.list","location.list","machine.rename","daemon.status","internal.agent_records","internal.resume_records","internal.ensure_route","internal.attach_resize","internal.deliver_start_result","internal.deliver_wait_notice","internal.deliver_notice","internal.command_reply"],"topics":["agents","attach"],"machine":{"boot_id":"55555555-5555-4555-8555-555555555555","name":"devbox","ssh_cleans_processes":true}}}
{"jsonrpc":"2.0","id":2,"method":"advertise","params":{"machines":[]}}
{"jsonrpc":"2.0","id":2,"result":{}}
{"jsonrpc":"2.0","method":"advertise","params":{"machines":[]}}
{"jsonrpc":"2.0","id":73,"method":"forward","params":{"route":["22222222-2222-4222-8222-222222222222"],"caller":{"kind":"ide","machine_id":"11111111-1111-4111-8111-111111111111"},"method":"call","params":{"op":"internal.attach_resize","args":{"viewer":81,"boot_id":"55555555-5555-4555-8555-555555555555","size":{"cols":100,"rows":30}}}}}
{"jsonrpc":"2.0","id":73,"result":{}}
{"jsonrpc":"2.0","method":"machine.sleeping","params":{}}
```

An agent on another machine replies to a waiting Shell command.

```jsonl daemon-machine
{"jsonrpc":"2.0","id":74,"method":"forward","params":{"route":["22222222-2222-4222-8222-222222222222"],"caller":{"kind":"agent","agent":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a2"},"root":{"machine_id":"11111111-1111-4111-8111-111111111111","agent_id":"a2"},"yolo":true},"method":"call","params":{"op":"internal.command_reply","args":{"request_id":"send-20","original":{"machine_id":"11111111-1111-4111-8111-111111111111","message_id":"m42"},"reply":{"reference":{"machine_id":"11111111-1111-4111-8111-111111111111","message_id":"m43"},"text":"Checks passed."}}}}}
{"jsonrpc":"2.0","id":74,"result":{}}
```

For a forwarded stop, the receiving daemon sends `stop_accepted` as a separate request.

```jsonl daemon-machine
{"jsonrpc":"2.0","id":75,"method":"forward","params":{"route":["22222222-2222-4222-8222-222222222222"],"caller":{"kind":"terminal","machine_id":"11111111-1111-4111-8111-111111111111"},"method":"call","params":{"op":"agent.stop","args":{"selection":{"kind":"targets","targets":[{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"}]}}}}}
{"jsonrpc":"2.0","id":101,"method":"stop_accepted","params":{"id":75,"result":{"items":[{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"idle","resumable":true},"status":"accepted"}]}}}
{"jsonrpc":"2.0","id":101,"result":{}}
{"jsonrpc":"2.0","id":75,"result":{"items":[{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"ended","resumable":true},"status":"stopped","exit":{"signal":"SIGHUP","at":"2026-11-20T17:03:00.000Z"}}]}}
```

An older peer rejects `stop_accepted` with `method_not_found` but still receives the final result of the forwarded stop.

```jsonl daemon-machine
{"jsonrpc":"2.0","id":76,"method":"forward","params":{"route":["22222222-2222-4222-8222-222222222222"],"caller":{"kind":"terminal","machine_id":"11111111-1111-4111-8111-111111111111"},"method":"call","params":{"op":"agent.stop","args":{"selection":{"kind":"targets","targets":[{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"}]}}}}}
{"jsonrpc":"2.0","id":102,"method":"stop_accepted","params":{"id":76,"result":{"items":[{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"idle","resumable":true},"status":"accepted"}]}}}
{"jsonrpc":"2.0","id":102,"error":{"code":-32601,"message":"Unexpected machine request.","data":{"reason":"method_not_found"}}}
{"jsonrpc":"2.0","id":76,"result":{"items":[{"target":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"agent":{"reference":{"machine_id":"22222222-2222-4222-8222-222222222222","agent_id":"a2"},"address":"a2@devbox","type":"managed","name":"Nova","cli":"codex","state":"ended","resumable":true},"status":"stopped","exit":{"signal":"SIGHUP","at":"2026-11-20T17:03:00.000Z"}}]}}
```

The Shell saves a connection with `facade machine add`.

```jsonl daemon-local
{"jsonrpc":"2.0","id":30,"method":"call","params":{"op":"machine.connect","args":{"transport":{"kind":"ssh","ssh_destination":"alice@devbox","ssh_args":["alice@devbox"],"remote_home":"/home/alice/.facade"},"kind":"saved","expected_machine_id":"22222222-2222-4222-8222-222222222222"}}}
{"jsonrpc":"2.0","id":30,"result":{"transport":{"kind":"ssh","ssh_destination":"alice@devbox","ssh_args":["alice@devbox"],"remote_home":"/home/alice/.facade"},"expected_machine_id":"22222222-2222-4222-8222-222222222222"}}
{"jsonrpc":"2.0","method":"connected","params":{"machine":{"machine_id":"22222222-2222-4222-8222-222222222222","boot_id":"55555555-5555-4555-8555-555555555555","name":"devbox","build":"1.0.1+example","ssh_cleans_processes":true},"first_connection":true}}
```

A saved SSH connection requires an interactive login.

```jsonl daemon-local
{"jsonrpc":"2.0","id":32,"method":"call","params":{"op":"machine.list","args":{}}}
{"jsonrpc":"2.0","id":32,"result":{"machines":[{"machine_id":"22222222-2222-4222-8222-222222222222","short_id":"22222222","name":"devbox","selector":"devbox","state":"ssh_interaction_required","connections":[{"machine_id":"22222222-2222-4222-8222-222222222222","initiator_machine_id":"11111111-1111-4111-8111-111111111111","kind":"saved","state":"ssh_interaction_required","ssh_interaction":{"message":"The SSH host key could not be verified.","command":["facade","machine","add"]}}]}]}}
```

The client removes a saved connection without revoking SSH authorization.

```jsonl daemon-local
{"jsonrpc":"2.0","id":31,"method":"call","params":{"op":"machine.remove","args":{"machine":"devbox","keep_authorization":true}}}
{"jsonrpc":"2.0","id":31,"result":{"machine_id":"22222222-2222-4222-8222-222222222222","name":"devbox","reachable":false,"transport":{"kind":"ssh","ssh_destination":"alice@devbox","ssh_args":["alice@devbox"],"remote_home":"/home/alice/.facade"}}}
```

The daemon rejects the only API version the client offers.

```jsonl daemon-local
{"jsonrpc":"2.0","id":3,"method":"hello","params":{"api_versions":[2],"build":"example","kind":"terminal"}}
{"jsonrpc":"2.0","id":3,"error":{"code":-32000,"message":"No common daemon API version.","data":{"reason":"protocol_incompatible","details":{"supported_api_versions":[1]}}}}
```

The request exceeds the line limit, so the daemon returns `null` for its ID.

```jsonl daemon-local
{"jsonrpc":"2.0","id":null,"error":{"code":-32000,"message":"The request exceeds the 64 MiB line limit.","data":{"reason":"capacity_exceeded"}}}
```

A newer build takes over (`facade upgrade`).

```jsonl daemon-local
{"jsonrpc":"2.0","id":70,"method":"call","params":{"op":"daemon.upgrade","args":{"program":"/opt/facade/1.0.1/facade","build":"1.0.1+example","daemon_api_versions":[1],"keeper_api_versions":[1]}}}
{"jsonrpc":"2.0","id":70,"result":{"from":"1.0.0+example","agent_count":1}}
{"jsonrpc":"2.0","method":"closing","params":{"build":"1.0.1+example"}}
{"jsonrpc":"2.0","method":"closing","params":{}}
```

## Not done

- The daemon does not downgrade requests automatically. If an older build cannot decode a request, the caller gets that
  build's error reason.
- Terminal input is never replayed. Once a paste begins, message delivery is never retried.
- MCP clients connect through the relay. The daemon's socket accepts no direct MCP connections.
- The daemon has no network listener. Other machines reach it only over SSH.

## Change guide

- Wire types, operations, topics and methods are defined in `framework/crates/base/src/protocol/api_v1/`. Method and
  error reason descriptions are in `framework/crates/base/tests/support/codegen.rs`. From `framework/`, run
  `FACADE_REGENERATE=1 cargo test --locked -p facade-base --test protocol_files` to regenerate `protocol.schema.json`,
  `protocol.ts`, the extension's copy of `protocol.ts` and the generated sections of this page and
  [daemon API types](daemon-api-types.md).
- The `facade-base` test `guide_examples` checks each `jsonl` example against its schema. The word after `jsonl`
  identifies the lane (`daemon-local`, `daemon-machine` or `relay`). The operations and topics in the `hello` examples
  must match the registry.
- For a change that breaks the contract, follow DAPI-41 and the
  [compatibility review](../../islands/engineering.md#compatibility-contracts).
- For a change of behavior, run the scenarios `--test protocol --test 'machines_*' --test 'takeover*'`.
