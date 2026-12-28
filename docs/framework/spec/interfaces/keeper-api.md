# Keeper API

## Guide

The keeper API is the private JSON-RPC 2.0 link between a Facade Framework daemon and its keeper, the process that
is the parent of every CLI and holds each CLI's terminal. Because the keeper holds the terminals, a CLI and its
terminal survive a daemon replacement, and the daemon's copy survives a keeper replacement. This document covers
the handshake, starting, stopping and syncing CLIs, passing terminal handles, exit reports and the daemon
watchdog. Only an authenticated daemon of the same home uses it. The machine-readable contract is
[`keeper.schema.json`](../../../../framework/protocol/keeper.schema.json); the line format and error envelope are
the [daemon API's](daemon-api.md).

```mermaid
sequenceDiagram
  participant D as Daemon
  participant K as Keeper
  participant C as CLI
  D->>K: hello (api_versions)
  K-->>D: api_version, build, held agents
  loop every second
    D->>K: daemon.ping
  end
  D->>K: agent.start (command, env, cwd, size)
  K->>C: start in a new terminal
  K-->>D: pid, birth + terminal copy
  D->>K: agent.stop
  K->>C: SIGHUP, then SIGKILL after 3 s
  K-->>D: changed (kind exit)
```

### Rules

1. **KAPI-1** The daemon offers its enabled versions in `hello`; the keeper picks the highest common one and returns
   it with its build and the agents it holds: `agent_id`, `pid`, `birth`, and `stopping` when true. A malformed
   offer is `-32602 invalid_argument`; a disjoint one is `-32000 protocol_incompatible` with the keeper's
   `supported_api_versions`. After a disconnect, the daemon reconciles its records with the agents the next
   `hello` lists.
2. **KAPI-2** The link uses the keeper socket or pipe beside the daemon's, with the same home key. The keeper checks
   the peer's user, process ID and birth against `framework/daemon.lock`; the daemon checks the keeper against
   `framework/keeper.lock`. A newly admitted connection replaces the old one.
3. **KAPI-3** Calls need one successful `hello` and carry request IDs. `args` is always an object; unknown
   operations and fields are `invalid_argument`.
4. **KAPI-4** `agent.start` takes a nonempty command, the complete environment, an absolute working folder and a
   size. The keeper starts the CLI in a new terminal as its parent, keeps one copy and returns the process ID,
   birth and a terminal copy.
5. **KAPI-5** A birth token is an opaque string; with the process ID it identifies a process. The keeper checks both
   before it gives or takes a terminal.
6. **KAPI-6** `agent.sync` gives the terminal to the side that lacks it, as the sync table shows.
7. **KAPI-7** At most one terminal travels with a line: on a start response, a sync request or a sync response. On
   macOS and Linux it is one PTY master attached with `SCM_RIGHTS` to the line's first byte. On Windows the sender
   duplicates the handles into the receiver and lists them in a top-level `terminal` object: `input`, `output` and
   `job`, and optionally `signal`. The receiver owns the copies and closes the ones it does not use. The transport
   takes the handles off before the ordinary JSON-RPC decoder reads the line.
8. **KAPI-8** `agent.stop` answers at once. On Unix the keeper sends SIGHUP to the CLI's process group, then SIGKILL
   when the CLI exits or three seconds pass; a repeated stop keeps the first deadline. On Windows the keeper
   releases its signal pipe copy and ends the CLI's job.
9. **KAPI-9** An `agent.stop` request can include `creator_stop`, which identifies the CLI process the agent's
   creator asked to stop. The keeper checks that the process ID and birth token match the CLI it holds. Before
   stopping the CLI, the keeper records its acceptance of the request in the run folder. Without this record, the
   creator may still receive an exit notice after recovery. The daemon sends `creator_stop` without checking
   `stop_receipts`. The keeper still includes `stop_receipts: true` in its `hello` response because daemons in
   versions 0.1.0 and 0.1.1 send `creator_stop` only when this flag is set.
10. **KAPI-10** The keeper reports each end with an id-less `changed` of kind `exit`. On Unix only the keeper that
    started a CLI knows its code or signal; on Windows any keeper holding the process handle can read the code.
11. **KAPI-11** The daemon pings once a second after `hello`. After 15 seconds without one the keeper kills the
    daemon. After a crash or watchdog stop, a keeper holding CLIs restarts the daemon with a delay of 0.5 seconds,
    doubling up to 30 seconds and resetting after 60 seconds of running. A keeper holding no CLIs exits when the
    daemon ends. [Verified clean takeovers](../../islands/keeper.md#when-the-daemon-changes)

### API versions

<!-- generated: versions -->

| API | Versions this build supports |
|---|---|
| Keeper API | `[1]` |

<!-- end generated: versions -->

### Sync

| Sync request carries a terminal | Keeper already holds the CLI | Result |
| --- | --- | --- |
| No | Yes | The keeper verifies identity and returns its terminal copy. |
| Yes | No | The keeper verifies identity and takes the terminal. If the CLI already exited, it answers before sending the exit notification. |
| Yes | Yes | The keeper verifies identity and closes the duplicate it received. |
| No | No | The keeper returns `not_found`. |

### Scenarios

- A daemon connects to the keeper that holds a1, pings, starts a2 with a Unix terminal copy, syncs a1, stops a2
  and asks for a2's terminal after it ended.

```jsonl keeper
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"api_versions":[1]}}
{"jsonrpc":"2.0","id":1,"result":{"api_version":1,"build":"1.0.0+example","agents":[{"agent_id":"a1","pid":5113,"birth":"123456789"}],"stop_receipts":true}}
{"jsonrpc":"2.0","id":2,"method":"call","params":{"op":"daemon.ping","args":{}}}
{"jsonrpc":"2.0","id":2,"result":{}}
{"jsonrpc":"2.0","id":3,"method":"call","params":{"op":"agent.start","args":{"agent_id":"a2","command":["/usr/local/bin/codex","--model","gpt-6.2-sol"],"env":{"HOME":"/home/alice","PATH":"/usr/local/bin:/usr/bin","TERM":"xterm-256color"},"cwd":"/work/app","size":{"cols":120,"rows":40}}}}
{"jsonrpc":"2.0","id":3,"result":{"pid":5114,"birth":"123456910"}}
{"jsonrpc":"2.0","id":4,"method":"call","params":{"op":"agent.sync","args":{"agent_id":"a1","pid":5113,"birth":"123456789"}}}
{"jsonrpc":"2.0","id":4,"result":{}}
{"jsonrpc":"2.0","id":5,"method":"call","params":{"op":"agent.stop","args":{"agent_id":"a2","creator_stop":{"pid":5114,"birth":"123456910"}}}}
{"jsonrpc":"2.0","id":5,"result":{}}
{"jsonrpc":"2.0","method":"changed","params":{"kind":"exit","agent_id":"a2","exit":{"signal":"SIGHUP","at":"2026-11-20T17:03:00.000Z"}}}
{"jsonrpc":"2.0","id":6,"method":"call","params":{"op":"agent.sync","args":{"agent_id":"a2","pid":5114,"birth":"123456910"}}}
{"jsonrpc":"2.0","id":6,"error":{"code":-32000,"message":"Keeper no longer holds a2.","data":{"reason":"not_found"}}}
```

- On Windows, after the link is authenticated and a version negotiated, a replacement keeper receives a1's
  terminal; the numbers are handles duplicated into the keeper.

```jsonl keeper-windows
{"jsonrpc":"2.0","id":7,"method":"call","params":{"op":"agent.sync","args":{"agent_id":"a1","pid":5113,"birth":"134292990000000000"}},"terminal":{"input":796,"output":800,"job":804,"signal":808}}
{"jsonrpc":"2.0","id":7,"result":{}}
```

- A daemon that only knows version 2 meets a version 1 keeper. The refusal keeps the request ID.

```jsonl keeper
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"api_versions":[2]}}
{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"No common keeper API version.","data":{"reason":"protocol_incompatible","details":{"supported_api_versions":[1]}}}}
```

- A replacement keeper on Unix sees a1 end. It knows when, but not the code or signal.

```jsonl keeper
{"jsonrpc":"2.0","method":"changed","params":{"kind":"exit","agent_id":"a1","exit":{"at":"2026-11-20T17:04:00.000Z"}}}
```

### Why it works this way

- The keeper, not the daemon, is the CLIs' parent, so a daemon upgrade or crash does not end them.
- Each side keeps a terminal copy, so either process can be replaced while the other hands its copy back.
- The PID and birth pair stops a reused process ID from taking another CLI's terminal or signal.

### Not done

- No access for clients other than the home's own daemon.
- No terminal I/O over this link: the daemon reads and writes the terminal copy it holds.
- No exit code for a CLI adopted by a replacement keeper on Unix.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| KAPI-1 | WHEN the daemon sends `hello`, THE keeper MUST select the highest common version and list its held agents, or answer `invalid_argument` for a malformed offer and `protocol_incompatible` with its supported versions for a disjoint one. | `framework/crates/keeper/src/requests.rs` `admit`; `framework/crates/keeper/src/link.rs` `set_api_version` | `framework/tests/tests/keeper.rs` `keeper_v1_handshake_and_native_terminal_ownership`; `framework/tests/tests/protocol.rs` `a_prerelease_range_offer_is_refused_and_the_keeper_keeps_the_live_process` | implemented |
| KAPI-2 | IF a connecting process is not the daemon recorded in `framework/daemon.lock` (user, PID and birth), THEN THE keeper MUST refuse it; THE daemon MUST authenticate the keeper against `framework/keeper.lock`. | `framework/crates/keeper/src/link.rs` `prove`; `framework/crates/kernel/src/runtime/runs/keeper_link/client.rs` | `framework/tests/tests/keeper.rs` `the_keeper_refuses_every_process_but_its_own_daemon_at_hello` | implemented |
| KAPI-3 | IF a call precedes a successful `hello`, or names an unknown operation or field, THEN THE keeper MUST answer `invalid_argument`. | `framework/crates/base/src/protocol/api_v1/keeper.rs` `decode_call`; `framework/crates/keeper/src/requests.rs` `unexpected_terminal` | `framework/crates/base/tests/guide_examples.rs` `keeper_examples_match_the_published_schema` | implemented |
| KAPI-4 | WHEN `agent.start` arrives, THE keeper MUST start the CLI as its child in a new terminal (Unix: a PTY in its own session and process group; Windows: a pseudo console in its own job), keep one terminal copy and answer with the PID, birth and a terminal copy. | `framework/crates/keeper/src/cli.rs` `spawn`; `framework/crates/keeper/src/terminal.rs` `open` | `framework/tests/tests/keeper.rs` `keeper_v1_handshake_and_native_terminal_ownership`, `agents_do_not_inherit_other_ptys_or_launcher_fds` | implemented |
| KAPI-5 | WHEN a sync gives or takes a terminal, THE keeper MUST match the PID and birth, and answer `invalid_argument` when both sides hold the CLI with different identities. | `framework/crates/keeper/src/cli.rs` `adopt`, `share_master` | `framework/tests/tests/keeper.rs` `a_dead_keeper_is_replaced_and_the_daemon_keeps_every_terminal` | implemented |
| KAPI-6 | WHEN `agent.sync` arrives, THE keeper MUST return its copy if only it holds the CLI, take the daemon's copy if only the daemon does, close a duplicate if both do, and answer `not_found` if neither does. | `framework/crates/keeper/src/cli.rs` `adopt`, `share_master` | `framework/tests/tests/keeper.rs` `a_keeper_dying_after_the_daemon_registered_a_start_hands_the_run_over` | implemented |
| KAPI-7 | WHEN a line carries a terminal, THE sender MUST attach exactly one PTY master with `SCM_RIGHTS` on Unix, or duplicate the handles into the authenticated receiver and list them in `terminal` on Windows; THE receiver MUST close the copies it does not use. | `framework/crates/keeper/src/link.rs` `write`; `framework/crates/base/src/platform/sockets/client/windows.rs` `transfer` | `framework/tests/tests/keeper.rs` `keeper_v1_native_fixture`; `framework/tests/tests/endings.rs` `agents_another_keeper_took_over_leave_no_handle_of_their_terminals` | implemented |
| KAPI-8 | WHEN `agent.stop` arrives, THE keeper MUST answer, send SIGHUP to the verified process group and SIGKILL at the CLI's exit or after three seconds (Windows: release its signal pipe copy and end the job); a repeated stop MUST keep the first deadline. | `framework/crates/keeper/src/cli.rs` `begin_stop`, `kill_deadline`, `kill_group`; `framework/crates/keeper/src/requests.rs` `STOP_TIMEOUT` | `framework/tests/tests/keeper.rs` `a_stopped_cli_is_still_running_and_a_stop_ends_it`; `framework/tests/tests/agents.rs` `a_stop_ends_a_cli_that_holds_its_console_s_closing_up_and_its_children_at_3_seconds` | implemented |
| KAPI-9 | WHEN `agent.stop` includes `creator_stop`, THE keeper MUST verify that the process ID and birth token match the CLI it holds and MUST record its acceptance of the request in the run folder before stopping the CLI. THE keeper MUST include `stop_receipts: true` in its `hello` response. | `framework/crates/keeper/src/requests.rs` `accept_creator_stop`; `framework/crates/base/src/stop_receipt.rs` | `framework/tests/tests/notices.rs` `a_creator_stop_accepted_by_the_keeper_is_silent_even_if_its_reply_is_lost` | implemented |
| KAPI-10 | WHEN a held CLI ends, THE keeper MUST send one id-less `changed` of kind `exit`, with the code or signal where it can know them. | `framework/crates/keeper/src/keeper/mod.rs` `report_exit`; `framework/crates/keeper/src/cli.rs` `exit_unknown` | `framework/tests/tests/keeper.rs` `a_dead_keeper_is_replaced_and_the_daemon_keeps_every_terminal` | implemented |
| KAPI-11 | WHILE the daemon is connected, IT MUST ping every second; IF 15 seconds pass without a ping, THEN THE keeper MUST kill the daemon and, WHILE it holds CLIs, start a new one with backoff from 0.5 to 30 seconds, reset after 60 seconds of running. | `framework/crates/keeper/src/requests.rs` `PING_TIMEOUT`, `MIN_RESTART_DELAY`, `MAX_RESTART_DELAY`, `RESTART_DELAY_RESET`; `framework/crates/keeper/src/supervisor.rs` `deadline`, `launch` | `framework/tests/tests/keeper.rs` `when_both_services_pause_past_the_watchdog_at_most_the_daemon_is_replaced`; `framework/tests/tests/lifecycle.rs` `a_replacement_keeper_after_the_first_ping_uses_the_runtime_watchdog` | implemented |

### Methods

<!-- generated: methods -->

| Name | Description |
|---|---|
| `hello` | Selects the highest common keeper API version and lists the CLIs the keeper holds. |
| `call` | Runs a keeper operation. Params are `op`, a name from the table below, and `args`, that operation's argument object. |
| `changed` | Reports that a CLI ended (`AgentChange`). |

<!-- end generated: methods -->

### Operations

Operations available to `call`. Set `op` to the name and `args` to its arguments.

<!-- generated: operations -->

| Name | Arguments | Result | Audience | Description |
|---|---|---|---|---|
| `agent.start` | [`StartArgs`](#startargs) | [`StartResult`](#startresult) | authenticated daemon | Starts the agent's CLI in a new terminal, as its parent: on Unix a PTY, in a session and process group of its own; on Windows a pseudo console, in a job of its own. Answers once the program runs, with the terminal. Fails with `invalid_argument` for an empty command or an agent it holds, and `unavailable` where the terminal, the program, the folder or the CLI's birth cannot be had. |
| `agent.stop` | [`StopArgs`](#stopargs) | [`EmptyResult`](#emptyresult) | authenticated daemon | Hangs up and answers, then kills once the CLI ends or 3 seconds pass, whichever comes first; a repeated stop keeps the first deadline. On Unix it sends SIGHUP, then SIGKILL, to the CLI's process group; a group whose leader cannot be proved gets no signal, and the stop still answers. On Windows it closes the keeper's copy of the signal pipe, after the daemon let go of its own, then calls `TerminateJobObject` on the CLI's job. Fails with `not_found` for an agent it does not hold. |
| `agent.sync` | [`SyncArgs`](#syncargs) | [`EmptyResult`](#emptyresult) | authenticated daemon | Gives the terminal to the side that lacks it. A request without one is answered with the keeper's; one with a terminal for a CLI the keeper lacks is held, and watched until it ends: without its exit code on Unix, with it on Windows. A CLI that has already ended is answered as held and reported ended at once. Both sides holding one, the process ID and birth must match (`invalid_argument` otherwise); neither, `not_found`. |
| `daemon.ping` | [`PingArgs`](#pingargs) | [`EmptyResult`](#emptyresult) | authenticated daemon | Tells the keeper the daemon is alive; send it once a second from hello on. After 15 seconds without one, the keeper kills the daemon: SIGKILL on Unix, `TerminateProcess` on Windows. |

<!-- end generated: operations -->

### Error reasons

<!-- generated: reasons -->

| Reason | When |
|---|---|
| `invalid_argument` | Invalid framing, handshake order, API versions, parameters or terminal resource. |
| `not_found` | The target is missing, or neither side has its terminal. |
| `unavailable` | The keeper could not start, identify or acquire the CLI or its terminal. |
| `protocol_incompatible` | No common keeper API version. Details give supported_api_versions. |
| `capacity_exceeded` | The line exceeded the 64 MiB limit. |

<!-- end generated: reasons -->

### Types

<!-- generated: types -->

| Type | Field | Definition | Required | Description |
|---|---|---|---|---|
| <a id="agentchange"></a>`AgentChange` | | `{ readonly kind: 'exit'; readonly agent_id: string; readonly exit: ProcessExit }` | |  |
| <a id="agentkind"></a>`AgentKind` | | `'managed' \| 'guest'` | |  |
| <a id="agentlabel"></a>`AgentLabel` | | object | |  |
| | `reference` | `AgentRef` | yes |  |
| | `address` | `string` | yes |  |
| | `type` | `AgentKind` | yes |  |
| | `name` | `string` | yes |  |
| | `cli` | `string` | yes |  |
| | `state` | `AgentState` | yes |  |
| | `resumable` | `boolean` | yes |  |
| <a id="agentref"></a>`AgentRef` | | object | |  |
| | `machine_id` | `string` | yes |  |
| | `agent_id` | `string` | yes |  |
| <a id="agentstate"></a>`AgentState` | | `'starting' \| 'working' \| 'waiting_for_you' \| 'just_done' \| 'idle' \| 'error' \| 'ended' \| 'unknown' \| 'online'` | | The agent's current state. |
| <a id="apiversions"></a>`ApiVersions` | | `number[]` | |  |
| <a id="emptyresult"></a>`EmptyResult` | | `Record<string, never>` | | An empty success result: `{}`. |
| <a id="endreason"></a>`EndReason` | | `'terminal_closed'` | | Why an exit has no code or signal. |
| <a id="errorbody"></a>`ErrorBody` | | object | |  |
| | `code` | `number` | yes |  |
| | `message` | `string` | yes |  |
| | `data` | `ErrorData` | yes |  |
| <a id="errordata"></a>`ErrorData` | | object | |  |
| | `reason` | `string` | yes |  |
| | `details` | `{ readonly [key: string]: unknown }` | no |  |
| <a id="heldagent"></a>`HeldAgent` | | object | |  |
| | `agent_id` | `string` | yes | The local agent's opaque ID. |
| | `pid` | `number` | yes |  |
| | `birth` | `string` | yes | The operating system's process birth value, compared for equality. |
| | `stopping` | `boolean` | no |  |
| <a id="helloparams"></a>`HelloParams` | | object | |  |
| | `api_versions` | `ApiVersions` | yes |  |
| <a id="helloresult"></a>`HelloResult` | | object | |  |
| | `api_version` | `number` | yes |  |
| | `build` | `string` | yes |  |
| | `agents` | `HeldAgent[]` | yes |  |
| | `stop_receipts` | `boolean` | no | Accepts a process identity in `stop` and keeps the receipt locally. |
| <a id="pingargs"></a>`PingArgs` | | `Record<string, never>` | |  |
| <a id="processexit"></a>`ProcessExit` | | object | | A recorded CLI exit. Without a code or signal, its status is unavailable; do not treat it as exit code zero. |
| | `code` | `number` | no | The exit code, if the CLI exited normally and its status is known. On Windows every exit has one: the process's 32-bit exit code carried as an `i32`, so that 0xC000013A is -1073741510. |
| | `signal` | `string` | no | The terminating signal name, such as `SIGKILL`. Signal numbers vary by system. Never on Windows. |
| | `reason` | `EndReason` | no | Why no code or signal is available, if known. If all three fields are absent, the exit status is unavailable. |
| | `at` | `string` | yes | The exit time in UTC ISO 8601 format with milliseconds. For an exit without a code or signal, the time Facade Framework noticed it. |
| <a id="processidentity"></a>`ProcessIdentity` | | object | | A process ID with the process's birth value. The birth value tells a process apart from a later one given the same ID: on Linux, its start time from `/proc/<pid>/stat`; on macOS, its start time in seconds and microseconds; on Windows, its creation time in 100-nanosecond intervals. |
| | `pid` | `number` | yes | The process ID. |
| | `birth` | `string` | yes | The process's birth value. |
| <a id="protocolmismatchdetails"></a>`ProtocolMismatchDetails` | | object | |  |
| | `offered_api_versions` | `ApiVersions` | no |  |
| | `supported_api_versions` | `ApiVersions` | yes |  |
| | `agents` | `AgentLabel[]` | no |  |
| <a id="startargs"></a>`StartArgs` | | object | |  |
| | `agent_id` | `string` | yes |  |
| | `command` | `string[]` | yes | The program followed by its arguments. |
| | `env` | `{ readonly [key: string]: string }` | yes | The CLI's complete environment. |
| | `cwd` | `string` | yes | The resolved working directory. |
| | `size` | `{ readonly cols: number; readonly rows: number }` | yes |  |
| <a id="startresult"></a>`StartResult` | | object | |  |
| | `pid` | `number` | yes |  |
| | `birth` | `string` | yes |  |
| <a id="stopargs"></a>`StopArgs` | | object | |  |
| | `agent_id` | `string` | yes |  |
| | `creator_stop` | `ProcessIdentity` | no | For a creator's first stop, the exact process to record before it is stopped. |
| <a id="syncargs"></a>`SyncArgs` | | object | |  |
| | `agent_id` | `string` | yes |  |
| | `pid` | `number` | yes |  |
| | `birth` | `string` | yes |  |
| <a id="windowsterminal"></a>`WindowsTerminal` | | object | |  |
| | `input` | `number` | yes |  |
| | `output` | `number` | yes |  |
| | `job` | `number` | yes |  |
| | `signal` | `number` | no |  |

<!-- end generated: types -->

### Invariants

- Only the home's authenticated daemon talks to its keeper, and one connection at a time.
- A terminal handle crosses the link only with a start response or a sync, never with any other line.
- A CLI's terminal always has a holder while the CLI runs: the keeper, the daemon or both.
- The keeper reports each CLI's end once.

### Change guide

- Wire types and operations: `framework/crates/base/src/protocol/api_v1/keeper.rs`; reasons: `KEEPER_REASONS` in
  `framework/crates/base/tests/support/codegen.rs`. Regenerate with
  `FACADE_REGENERATE=1 cargo test -p facade-base --test protocol_files`, which rewrites `keeper.schema.json` and the
  regions of this file.
- The `jsonl` examples here (lanes `keeper` and `keeper-windows`) are checked by
  `cargo test -p facade-base --test guide_examples`.
- Behavior: `framework/crates/keeper/` and `framework/crates/kernel/src/runtime/runs/keeper_link/`; run
  `cargo test -p facade-scenarios --test keeper --test lifecycle --test notices`.
- Version changes follow DAPI-41 in the [daemon API](daemon-api.md): the keeper's versions are its own.

### Pitfalls

- On Unix a replacement keeper cannot read an adopted CLI's exit status; do not report a guessed code (KAPI-10).

### Inconsistencies and open questions

- KAPI-3 is covered only by schema examples, not by a scenario that sends a call before `hello`. Option: add one to
  `framework/tests/tests/keeper.rs`.
