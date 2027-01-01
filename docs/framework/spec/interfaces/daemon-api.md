# Daemon API

Use DAPI for the JSON-RPC 2.0 handshake, calls, watches, views, errors and takeover.
Shell and editors are clients. Peer daemons use SSH. The relay uses [its own handshake](../../islands/relay.md#with-the-daemon).

Read this page before you change the protocol or write a client. See [daemon API types](daemon-api-types.md) for type
definitions and [keeper API](keeper-api.md) for the protocol between daemon and keeper. The machine-readable contract is
in `framework/protocol/protocol.schema.json` and the TypeScript definitions in
`framework/protocol/protocol.ts`.

## Rules

| ID | Rule |
| --- | --- |
| DAPI-1 | THE daemon MUST listen on the socket or pipe named by the home key (DAPI-2). |
| DAPI-2 | THE home key MUST be the first five bytes of SHA-256 of the home path's UTF-8 (invalid bytes as U+FFFD), as ten lowercase hex digits. |
| DAPI-3 | Retired. See SEC-14 and SEC-15. |
| DAPI-4 | Retired. See LIFE-38 and LIFE-39. |
| DAPI-5 | IF a request line exceeds 64 MiB with its newline, THEN THE daemon MUST answer `capacity_exceeded` with a null ID and close the connection. |
| DAPI-6 | WHEN a request carries an ID, THE daemon MUST answer once with that ID and exactly one of `result` or `error`; THE daemon MUST NOT answer a notification. WHEN a stop has a complete admission result, THE daemon MUST send one `stop_accepted` notice for the outstanding call. |
| DAPI-7 | WHEN a client sends `hello`, THE daemon MUST select the highest common API version, answer `invalid_argument` for a malformed offer and `protocol_incompatible` with `supported_api_versions` for a disjoint one; THE client MUST refuse a selection outside its offer. |
| DAPI-8 | WHEN `hello` succeeds, THE daemon MUST list the operations and topics of the client kind. IF a request precedes `hello` or names an unknown method, operation or topic, THEN THE daemon MUST refuse it. |
| DAPI-9 | IF arguments hold an unknown field or discriminant, THEN THE daemon MUST answer `invalid_argument` before the operation runs. |
| DAPI-10 | Retired. See LIFE-3. |
| DAPI-11 | Retired. See LIFE-4, LIFE-6, LIFE-7, LIFE-8 and NET-27. |
| DAPI-12 | Retired. See SEC-1, SEC-7, SEC-8, SEC-10 and SEC-26. |
| DAPI-13 | WHEN `agent.list` has no scope, THE daemon MUST query reachable machines in parallel and return their statuses; WHEN the scope is `local`, THE daemon MUST NOT use SSH; WHEN the named machine fails, THE call MUST fail. Shell and MCP lists omit accepted stops, `agent.inspect` shows them to Shell and MCP callers as ended by that stop, with its `stopped_by`, and the `agents` watch shows them so to every watcher until the exit; the editor's `agent.list` and `agent.inspect` keep actual run states. |
| DAPI-14 | Retired. See NET-24. |
| DAPI-15 | Retired. See NET-9, NET-10, NET-11, NET-29 and NET-34. |
| DAPI-16 | IF the Shell names a machine in a `cli.list` or `agent.resume_list` request and the machine, once awake, does not answer within the time limit in NET-26, THEN THE daemon MUST return `unavailable`. |
| DAPI-17 | WHEN a managed agent's session is captured, a turn ends or the agent ends, THE daemon MUST read the native session name. WHEN the CLI accepts the first recorded submission or the agent enters Error, THE daemon MUST try once to fill a missing name. THE daemon MUST save a name only while its record still holds the same session. WHEN any caller lists, inspects or subscribes to agents, THE daemon MUST give each managed agent's `session_name` from its record without reading the CLI's files. |
| DAPI-18 | WHEN `agent.screen` runs, THE daemon MUST return up to the requested number of logical lines (1 to 2,000, default 50). THE daemon MUST read the lines as specified in TERM-11 and mark them as specified in TERM-12. |
| DAPI-19 | WHEN an agent enters a wait or error state, or its holder accepts a request to stop the run or determines that the stop has failed, THE daemon MUST immediately publish the agent's updated record to each established `agents` watch that can see the agent. For other state changes of a running agent, THE daemon MUST schedule publication for 200 ms after the first change, coalesce intervening updates and publish the latest state. WHEN a record goes, THE daemon MUST send `removed` with its cause. WHEN a remote machine becomes `synced`, THE view MUST include all its visible agent records, including ended ones. WHEN the machine view changes an agent's displayed address, THE daemon MUST publish its current address to the watch (LIFE-2). |
| DAPI-20 | WHEN `agent.start` runs, THE daemon MUST check settings, permissions, the CLI and the folder before it creates a worktree or a process. |
| DAPI-21 | WHEN `agent.stop` runs, THE daemon MUST resolve each explicit reference for the stop operation. THE daemon MUST make one admission decision per distinct run and settle each distinct target once, both in first-seen order. THE daemon MUST send one complete admission notice. LIFE-11 defines the targets of a scoped stop. IF the caller stops waiting, THEN THE holder MUST continue each stop it has accepted. |
| DAPI-22 | WHEN the resume list offers a saved session, THE daemon MUST give its shortest unique `session_selector` of eight characters, else its full ID; WHEN it offers an ended agent, THE daemon MUST give the `session_name` the agent's record holds, to every caller, without reading the CLI's files; WHEN `agent.resume` gets a listed `target`, THE daemon MUST resume exactly that record or session. |
| DAPI-23 | WHEN `agent.send` saves a message, THE daemon MUST return the message address assigned by the recipient's machine and MUST verify each reply target where the request enters. |
| DAPI-24 | WHEN Facade Framework submits a message in a terminal, THE daemon MUST report `enter_written`. THE daemon MUST confirm delivery only under MSG-35, either from a frame read after Enter that shows the box cleared or from a new report of work if the CLI was not reporting work at Enter. |
| DAPI-25 | WHEN `wait_for` is `inbox`, `delivery` or `result`, THE daemon MUST answer at that point and report the outcome in the call; WHEN it is absent, THE daemon MUST keep the released 30-second delivery wait and receipt replay. |
| DAPI-26 | WHEN a decoded send with `time_left_ms` arrives, THE daemon MUST spend that budget from receipt, including admission, and MUST cap an explicit wait at 300 seconds for a Terminal and 30 seconds for an MCP actor. Each forward MUST carry only the time left for the peer exchange, and its deadline MUST cap the receiver's send, except where MSG-55 moves a paste's deadline past it; there the forward's deadline MUST bound only how long the sender waits. |
| DAPI-27 | Retired. See MSG-13. |
| DAPI-28 | WHEN `agent.start` or `agent.send` repeats a `request_id` within an hour, THE daemon MUST return the original outcome and MUST NOT repeat the operation. |
| DAPI-29 | Retired. See LIFE-31. |
| DAPI-30 | Retired. See SEC-16 and SEC-17. |
| DAPI-31 | WHEN `agent.type` carries a sequence, THE daemon MUST check the whole batch against the 1 MiB input limit and key limits and admit it once, ahead of later input. |
| DAPI-32 | WHEN `attach.shell` is the first operation after a Terminal hello, THE daemon MUST dedicate the connection to that view, send final output before `exit` and close after at most one second of drain; IF the connection already carried another operation, THEN THE daemon MUST refuse the watch. |
| DAPI-33 | WHEN a remote subscription is lost, THE daemon MUST send `watch_ended`. |
| DAPI-34 | IF a call with an ID cannot fit the connection's 16 calls, its 8 MiB outbox or the agent's 1 MiB input budget, THEN THE daemon MUST answer `capacity_exceeded`; WHEN a view falls behind 1 MiB, THE daemon MUST send a full redraw. |
| DAPI-35 | WHEN two daemons open a machine session, EACH MUST introduce its machine ID and boot ID and MUST acknowledge the initial `advertise` before routing over it. |
| DAPI-36 | WHEN a daemon receives `forward`, IT MUST check the next machine and the remaining time budget and decode the inner call with its own registry. |
| DAPI-37 | WHEN `machine.connect` names or implies an expected machine ID, THE daemon MUST refuse a different verified peer; WHEN the mode is saved, THE daemon MUST commit the normalized SSH arguments before `connected`. |
| DAPI-38 | WHEN `machine.list` runs, THE daemon MUST use its local machine table to answer the request and MUST NOT use SSH for that request. |
| DAPI-39 | WHEN a request fails, THE daemon MUST answer `{code, message, data: {reason, details?}}` with code -32700, -32600, -32601, -32602 or -32000. |
| DAPI-40 | WHEN an authorized send fails after its message was assigned, THE daemon MUST include `message_ref` and, where confirmed, `delivered_via` and `message_address`; WHEN a route fails, THE daemon MUST say whether the operation ran. |
| DAPI-41 | WHEN a change breaks the published contract of an operation, topic, field, default, permission or effect, THE change MUST take a new API version of that endpoint, and the replaced version MUST keep working for at least three months. |
| DAPI-42 | WHEN `daemon.upgrade` runs, THE daemon MUST refuse the takeover without a common daemon version, or, WHILE the keeper holds agents, without the keeper's selected version, and MUST leave the services as they were. |
| DAPI-43 | Retired. See LIFE-42. |
| DAPI-44 | Retired. See NET-48 and NET-49. |

### Details

Facts the rules above do not state:

- (DAPI-1) On Unix the socket is `/tmp/facade-framework-<uid>/daemon-<key>.sock`. On Windows the pipe is
  `\\.\pipe\facade-framework-daemon-<key>`.
- (DAPI-6) Request IDs are unsigned 64-bit integers, unique among outstanding requests on the connection. A valid
  `cancel` names a call on the same connection and returns `{}`. The response to the original call reports the outcome
  of that call. `start_queued` and `stop_accepted` identify the original call in `params.id`. `start_queued` also
  reports the destination's concurrent launch limit (START-63). Between machines, each report is a request with its own
  ID. The peer returns an empty result or, if it does not recognize the request, `method_not_found`. The original call
  still completes.
- (DAPI-7) The selected version holds for the whole connection.
- (DAPI-8) In the Audience column, `terminal` means the Shell and `ide` means an editor. `MCP actor` means an agent or
  Guest calling a tool through the relay. `machine forward` means a call forwarded by another daemon.
- (DAPI-9) `args` is always an object. Use `{}` for no arguments. Clients ignore unknown output fields and event
  kinds.
- (DAPI-13) `machines[].status` reports the outcome of this query on each machine. `machines[].state` describes the
  connection to that machine. An editor uses actual run states to restore its Pins.
- (DAPI-19) A remote machine can remain `pending` until its first snapshot arrives (NET-55). An agent's name and
  address can change, so clients keep exact references for Pins and use them to reconnect views.
- (DAPI-20) `worktree` names the new branch (LIFE-34). `folder_is_default` means the caller did not choose a folder,
  so a remote machine uses its own default. The daemon replies once it records the launch.
- (DAPI-21) The admission notice reports `accepted`, `failed` or `skipped` for each target and, for a scoped stop, the
  outcome on each machine. The notice shows the agent at admission. The final response shows the same run when the stop
  succeeds or fails. If another machine sends only a final response, the notice uses its outcomes and reports `accepted`
  for a confirmed exit. `agent.remove` keeps the agent's record if the stop fails.
- (DAPI-22) Setting `folder_scope` to `all` includes ended agents from every folder without adding saved sessions from
  other folders.
- (DAPI-23) `reply_to` takes `m42`, `m42@devbox`, an exact reference or the legacy `#m42`.
- (DAPI-25) For `wait_for`, `inbox` waits until the message is saved, `delivery` until the terminal submits it or the
  Guest reads it, and `result` until the recipient's first linked reply arrives.
- (DAPI-26) For an MCP tool call, the time budget starts when the relay first reads the request.
- (DAPI-28) A `request_id` contains 1 to 200 Unicode code points. A repeat must have the same sender and, for a send,
  the same recipient. The Shell and editors on one machine count as one sender. The daemon ignores other arguments when
  matching requests.
- (DAPI-31) For raw input, identify the agent by exact reference and encode the bytes as padded Base64. The 1 MiB
  limit counts every byte sent to the terminal, including paste markers.
- (DAPI-32) A dedicated connection for `attach.shell` keeps a stalled terminal from delaying other calls. View
  operations on that connection are limited to raw input for the target agent, `attach.resize` and `unwatch`. If `hello`
  omits `attach.shell`, use `attach`. With `allow_ended` and an exact reference, either topic can return an ended
  agent's final screen.
- (DAPI-34) If a line exceeds the outbox capacity, the daemon sends it alone once the queue is empty. Input without an
  ID waits for space instead of failing.
- (DAPI-35) `foreground: true` in a machine's `hello` marks a foreground connection. After the first `advertise`,
  route updates are notifications.
- (DAPI-36) A notice for an agent on another machine travels in an `internal.deliver_*` call. The recipient must
  belong to the receiving machine. The agent or message the call concerns must belong to the sending machine. Only
  versions 0.1.0 and 0.1.1 send `internal.deliver_start_result`, for a first prompt that failed. The receiving daemon
  writes the notice this version would have sent. A forwarded `attach` also returns `view` to the client's daemon for
  `internal.attach_resize`. The client receives only `watch` and `snapshot`.
- (DAPI-37) `facade machine add` saves a connection. `facade machine connect` opens a temporary one. Only saved
  connections can specify an expected machine ID. If the caller omits it, the daemon uses the ID saved for the same SSH
  arguments and remote home. If no such connection exists, it saves the ID the peer proves.
- (DAPI-38) `ssh_interaction.command` gives the repair command without the saved SSH arguments.
- (DAPI-39) `-32700` indicates a parse error, `-32600` an invalid request, `-32601` an unknown method, `-32602`
  invalid arguments or an unknown operation, and `-32000` any other failure. Clients act on reasons they recognize and
  display the error message for all others.
- (DAPI-40) `details.execution` is either `not_executed` or `outcome_unknown`. After `outcome_unknown`, check the
  current state before retrying. Retry a start or send only with its original `request_id`.
- (DAPI-41) The daemon API and the keeper API have versions of their own. A field added within a version is optional.
- (DAPI-42) During takeover, a client has 200 ms to reply to `closing` with its own `closing` notification. It then
  reconnects and restarts its watches. The keeper keeps the CLIs running and their terminals open.

## Views

To display a view from `attach` or `attach.shell`, start with the snapshot and apply changes in order.

- Set the terminal parser's size to the snapshot's `size` before processing `redraw`. Feed `output` and `redraw` bytes
  to the same parser in arrival order. A `redraw` replaces the visible screen and can change its size.
- Use the same character widths for every CLI (TERM-44 to TERM-46). Attach ignores the optional
  `narrow_selector` field in snapshots from older daemons. A Windows session opened with `narrow_selector`
  set to `true` can show a one-column shift after U+FE0F until the CLI redraws the line. The same can
  happen when a new daemon takes over such a session.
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

Use `watch` to subscribe to any topic below.

<!-- generated: topics -->

| Name | Arguments | Snapshot | Change | Audience | Description |
|---|---|---|---|---|---|
| `agents` | `NoArgs` | `AgentsSnapshot` | `AgentsChange` | terminal, ide, MCP actor, machine forward | Watch visible agent records. |
| `machines` | `NoArgs` | `MachineInfo[]` | `MachinesChange` | terminal, ide, MCP actor | Watch the local machine roster. |
| `attach` | `AttachArgs` | `ScreenSnapshot` | `ScreenChange` | terminal, ide, machine forward | Watch an agent's live or final terminal screen. |
| `attach.shell` | `AttachArgs` | `ScreenSnapshot` | `ScreenChange` | terminal | Watch an agent's terminal screen on a dedicated Shell connection. |

<!-- end generated: topics -->

## Operations

To use `call`, set `op` to the operation name and `args` to its arguments. Machine `scope` defaults to this machine
except for `agent.list`, which queries reachable machines (DAPI-13). `machine.remove` has a
[separate removal scope](daemon-api-types.md#machineremoveargs).

<!-- generated: operations -->

| Name | Arguments | Result | Audience | Description |
|---|---|---|---|---|
| `agent.list` | `AgentListArgs` | `AgentListResult` | terminal, ide, MCP actor | List active agents and Guests. |
| `agent.start` | `StartArgs` | `StartResult` | terminal, ide, MCP actor, machine forward | Start an agent. |
| `agent.stop` | `StopArgs` | `BatchStopResult` | terminal, ide, MCP actor, machine forward | Stop selected agents and report each outcome. |
| `agent.resume_list` | `ResumeListArgs` | `ResumeListResult` | terminal, ide, machine forward | Find agents and sessions that can be resumed. |
| `agent.resume` | `ResumeArgs` | `ResumeResult` | terminal, ide, machine forward | Resume an agent or a saved CLI session. |
| `agent.inspect` | `AgentTargetArgs` | `InspectResult` | terminal, ide, MCP actor, machine forward | Read an agent's status and attachments. |
| `agent.screen` | `ScreenArgs` | `ScreenText` | terminal, ide, MCP actor, machine forward | Read logical lines from an agent's screen. |
| `agent.type` | `AgentTypeArgs` | `TypeResult` | terminal, ide, MCP actor, machine forward | Send terminal input to an agent. |
| `agent.send` | `SendArgs` | `SendResult` | terminal, ide, MCP actor, machine forward | Send a message and report delivery. |
| `agent.remove` | `AgentTargetArgs` | `RemoveResult` | terminal, ide, MCP actor, machine forward | Stop an agent and remove its records. |
| `agent.rename` | `RenameArgs` | `RenameResult` | terminal, ide, MCP actor, machine forward | Change an agent's name. |
| `attach.resize` | `AttachResizeArgs` | `EmptyResult` | terminal, ide | Set the capacity of an attached view. |
| `cli.list` | `CliListArgs` | `CliListResult` | terminal, ide, MCP actor, machine forward | List CLIs available on a machine. |
| `location.list` | `LocationListArgs` | `LocationListResult` | terminal, ide, MCP actor, machine forward | List working locations on a machine. |
| `machine.list` | `NoArgs` | `MachineListResult` | terminal, ide, MCP actor | Read the local roster of known machines. |
| `machine.connect` | `MachineConnectArgs` | `MachineConnectResult` | terminal | Authorize a foreground machine connection. |
| `machine.remove` | `MachineRemoveArgs` | `MachineRemoveResult` | terminal, ide | Remove a saved connection. |
| `machine.rename` | `MachineRenameArgs` | `MachineRenameResult` | terminal, ide, machine forward | Change the name of a machine. |
| `daemon.status` | `StatusArgs` | `StatusResult` | terminal, ide, machine forward | Read a daemon's status. |
| `daemon.log` | `LogArgs` | `LogResult` | terminal, ide | Read the last lines of the local daemon log. |
| `daemon.upgrade` | `DaemonUpgradeArgs` | `DaemonUpgradeResult` | terminal | Arrange for a compatible build to take over. |
| `internal.agent_records` | `InternalAgentRecordsArgs` | `AgentLookupCandidate[]` | machine forward | Read visible agent records at their holder. |
| `internal.resume_records` | `NoArgs` | `ResumeCandidate[]` | machine forward | Read the holder's resumable agent records. |
| `internal.ensure_route` | `InternalEnsureRouteArgs` | `EmptyResult` | machine forward | Open saved connections along a machine route. |
| `internal.attach_resize` | `InternalAttachResizeArgs` | `EmptyResult` | machine forward | Set the capacity of a forwarded view at its holder. |
| `internal.deliver_start_result` | `InternalDeliverStartResultArgs` | `EmptyResult` | machine forward | Deliver a start receipt to its recipient. |
| `internal.deliver_wait_notice` | `InternalDeliverWaitNoticeArgs` | `EmptyResult` | machine forward | Deliver a wait notice to its recipient. |
| `internal.deliver_notice` | `InternalDeliverNoticeArgs` | `EmptyResult` | machine forward | Deliver an error, exit, or failed-send notice to its recipient. |
| `internal.command_reply` | `CommandReplyArgs` | `EmptyResult` | machine forward | Return a reply to the daemon waiting for it. |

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
  `daemon-api-types.md`.
- The `facade-base` test `guide_examples` checks each `jsonl` example against its schema. The word after `jsonl`
  identifies the lane (`daemon-local`, `daemon-machine` or `relay`). The operations and topics in the `hello` examples
  must match the registry.
- For a change that breaks the contract, follow DAPI-41 and the
  [compatibility review](../../engineering.md#compatibility-contracts).
- For a change of behavior, run the scenarios `--test protocol --test 'machines_*' --test 'takeover*'`.
