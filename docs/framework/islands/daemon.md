# daemon

The `facade-daemon` crate serves one Facade home. It keeps agent and message records, controls access to agents,
connects to other machines and asks the kernel to run the CLIs.

Read this page before you change `framework/crates/daemon/`. The [daemon API](../spec/interfaces/daemon-api.md) and
[MCP](../spec/interfaces/mcp.md) describe client requests. [Storage](../spec/interfaces/storage.md) describes the data
on disk. For behavior, see [lifecycle](../spec/lifecycle.md), [messaging](../spec/messaging.md),
[network](../spec/network.md) and [security](../spec/security.md).

## What it owns

- **The agent list** includes the number, name and record of each managed agent and Guest on this machine. The daemon
  also tracks which stop requests it has accepted.
- **The store**, `framework/facade.db`. Only the daemon writes and migrates it.
- **Messages**: their numbers, inboxes, deliveries and results, and the notices that Facade Framework itself writes.
- **Connections to other machines**: the saved ones, the open sessions and the routes.
- **The daemon's lifecycle** includes the work that keeps it running, shutdown and handover to a newer build. The daemon
  writes `framework/logs/daemon.log`.

## Boundaries

- The [keeper](keeper.md) owns the CLI processes. The [kernel](kernel.md) owns the runs, terminals, screens, typing,
  agent states and run folders. The daemon reaches all of these only through the kernel's
  [runtime](kernel-runs.md#runtime).
- In production code, the daemon names CLIs only in text that models read. Only tests use the [drivers](drivers.md)
  crate.
- The extension owns workspace membership and Pins.
- To remove a connection on the other machine, `machine.remove` needs an SSH login. The [facade](facade.md) program
  handles the login and passes `machine::remove_over_ssh` to `facade_daemon::serve` (SEC-48).

## Interface

| Who | How | Where it is defined |
| --- | --- | --- |
| The Shell and the editor | Calls and topics on the daemon's socket | [Daemon API](../spec/interfaces/daemon-api.md) |
| An MCP relay | A `relay:1` hello on the same socket, then MCP lines | [MCP](../spec/interfaces/mcp.md), [relay](relay.md) |
| Another machine's daemon | The same operations, forwarded over a machine session | [Daemon API](../spec/interfaces/daemon-api.md), [network](../spec/network.md) |
| The kernel | The daemon calls methods on `Runtime` and `Agent` and receives each run's `Events`. The kernel's typist calls the daemon's implementation of `Ledger` | [Runtime](kernel-runs.md#runtime) |
| The `facade` program | `serve` runs the daemon. `saved` reads the store without starting the daemon | `src/lib.rs`, `src/records/store/saved.rs` |

## How it works

### Where a request runs

`access` receives and dispatches each request. [ARCH-9 to ARCH-16](architecture.md#operations-that-span-islands) specify
the order in which the other child islands handle it.

| Request or event | Runs in |
| --- | --- |
| A line on the socket | `access/server/` reads it. `access/calls.rs` finds the operation and checks the caller |
| A tool call | `access/relays/` finds the run or Guest behind the relay. `access/mcp/` checks the arguments and calls the same operations |
| A watch | `access/topics.rs`, with the agents of other machines from `network/remote_agents.rs` |
| An operation on another machine's agent | `Network::forward` sends it to that machine, where `Access::serve_target` runs it for the original caller |
| A start | `Control::start`, then `Bus::send_start_prompt` if the caller supplied a prompt |
| A resume or a list of sessions | `control/resume.rs` |
| A stop or a removal | `control/stop.rs` |
| A message | `Bus::send` starts delivery. The typist reports progress through `bus/messages/handle.rs`. `bus/messages/settle.rs` settles the delivery |
| A machine operation | `network/machines.rs` |
| A change in a run's status, a session report or an exit | `Control::follow_run` |
| A handover to a newer build | `Lifecycle::take_over` |
| The daemon's own start | `start_and_serve` in `lib.rs`, with `Control::recover` and `Bus::take_up_messages` |

### The listed record

Clients see one record per agent. On each read, `records/agents.rs` combines the daemon's data with the kernel's current
status. Each keeps only its own part.

| Kept by the daemon | Kept by the kernel |
| --- | --- |
| The agent's name, CLI, folder, creator, root and YOLO, and whether it is a Guest | Its installed run, process, exit and size |
| Whether the daemon has accepted a request to stop the run | Its session, state, last submission, tools and title |
| Its messages, which the agent's typist accesses through `Ledger` | Its terminal, screen, typing and viewers |
| `framework/facade.db` | `framework/screens/` and `framework/runs/` |

- The daemon holds the agent's record lock while it reads the status and publishes the combined record. This keeps
  updates on the `agents` topic in order. Once the daemon accepts a stop, it shows the run as ended while the stop is
  pending (DAPI-13, DAPI-19). It publishes no further updates for a removed agent.
- A Guest has a daemon record but no kernel run. The daemon rejects requests to use a Guest's terminal.
- When an event carries a receipt, the daemon signs it after the store commits the change. When an installed run ends,
  the kernel retains it until the daemon signs the exit receipt. If the exit write fails, the daemon delays its own exit
  and retries after 0.5 seconds. The delay doubles on each failure up to 30 seconds (LIFE-14).

### Refusals

The daemon writes each refusal where it rejects the request. The text must explain the failure on its own because the
Shell, the editor and models all receive it. For an agent, `Network::agent_refusal` prefixes the text with the agent's
name and address. Only SSH failures have different wording for different readers (SEC-13).

### Storage format and migrations

[Storage](../spec/interfaces/storage.md) defines the tables, retention periods and migrations. In
`records/store/mod.rs`, `SCHEMA` defines the format and `migrate` updates it. `Store` owns the only connection that can
write. Other components get table handles and cannot start transactions. Keep each write that spans tables in a single
store function.

## Invariants

- The daemon acquires nested locks in the following order (ARCH-5). The same order applies to locks acquired by
  callbacks.
  1. Locks the daemon may hold while waiting for other work to finish. The daemon uses these locks when changing an
     agent's run, creating a worktree, updating saved machine records or the local machine's name, saving an outgoing
     message, admitting a relay, adding its Guest, handing over to a new daemon or handling a relay call. An operation
     holds at most one of these locks at a time, with two exceptions. During relay admission, the connection lock comes
     before the authentication lock, which comes before the lock for adding a Guest. During handover, the daemon
     acquires the handover lock before waiting for relay calls to release their permits.
  2. The lock on the table of starts in progress.
  3. The delivery lock, which protects open deliveries. An inbox read holds this lock while it rechecks the reader's
     identity. That check can acquire the locks on the agent list and the Guest list.
  4. The lock on the agent list.
  5. At most one other daemon lock, such as the lock on an agent's record, the Guest list, the reserved names or the
     store's connection. The network is the only exception at this level. It can nest the locks on the machine table, a
     session, the session's activity and the count of work in progress, in that order.
- The kernel's locks come last. While holding the lock on an agent's record, the daemon may acquire a kernel lock only
  to read the status of that agent's run. The kernel holds no locks when it calls `Ledger`.

## Change guide

- To change **an operation, a topic or a field**, start in base's `api_v1/daemon/`. Regenerate the files in
  `framework/protocol/` and update the [daemon API](../spec/interfaces/daemon-api.md) and its
  [types](../spec/interfaces/daemon-api-types.md).
- To change **a table or a stored value**, follow the [compatibility review](engineering.md#compatibility-contracts) and
  update [storage](../spec/interfaces/storage.md) (STORE-15).
- Add **each new lock** to the order above.

In `framework/`, run `scripts/test-all.sh target/daemon.log -- --locked -p facade-daemon`. Then run the relevant
scenarios below with the same script. Use `--locked -p facade-scenarios` and a separate `--test` for each name or
pattern.

| Changed | Scenarios |
| --- | --- |
| `access/server/`, topics | `protocol`, `watches` |
| `access/relays/`, `access/mcp/`, Guests | `'mcp*'`, `guests` |
| Starts, stops, resumes | `lifecycle`, `endings`, `resume`, `agents` |
| Recovery and handover | `recovery`, `'takeover*'`, `messages_restart` |
| Messages and notices | `messages`, `reliability`, `notices`, `prompts` |
| `network/` | `'machines_*'` |
