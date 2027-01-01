# daemon

The daemon owns one Facade home, its records, access decisions and machine connections.
See [storage](../spec/interfaces/storage.md) for disk state, [the API](../spec/interfaces/daemon-api.md) for clients
and [kernel](kernel.md) for terminal delivery.

## What it owns

- **The agent list** includes the number, name and record of each managed agent and Guest on this machine. The daemon
  also tracks which stop requests it has accepted.
- **The store**, `framework/facade.db`. Only the daemon writes and migrates it.
- **Messages**: their numbers, inboxes and deliveries, and the notices that Facade Framework itself writes.
- **Connections to other machines**: the saved ones, the open sessions and the routes.
- **The daemon's lifecycle** includes the work that keeps it running, shutdown and handover to a newer build. The daemon
  writes `framework/logs/daemon.log`.

## Boundaries

- The keeper owns the CLI processes. The kernel owns the runs, terminals, screens, typing,
  agent states and run folders. The daemon reaches all of these only through the kernel's
  runtime.
- In production code, the daemon names CLIs only in text that models read. Only tests use the drivers
  crate.
- The extension owns workspace membership and Pins.
- Removing a connection on the other machine needs an SSH login. Delegate that login to
  the Shell (SEC-48).

## Interface

| Who | How | Where it is defined |
| --- | --- | --- |
| The Shell and the editor | Calls and topics on the daemon's socket | `../spec/interfaces/daemon-api.md` |
| An MCP relay | A `relay:1` hello on the same socket, then MCP lines | `../spec/interfaces/mcp.md` and `relay.md` |
| Another machine's daemon | The same operations, forwarded over a machine session | `../spec/interfaces/daemon-api.md` and `../spec/network.md` |
| Kernel | Reports run events. The typist calls back to record delivery. | [Kernel runtime](kernel.md#runtime) |
| Shell | Can read saved state without starting a daemon | `../spec/interfaces/storage.md` |

## How it works

### Where a request runs

Check the caller in `access/`. Resolve a relay to a run or Guest before dispatch. Use the same
operations for MCP and socket calls. Forward a remote operation to the machine that owns the
agent. See ARCH-9 to ARCH-16 for the order.

### The listed record

Build each listed record from current kernel status and daemon data. Keep a single owner for each field.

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
Shell, the editor and models all receive it. For an agent, the daemon prefixes the text with the agent's
name and address. Only SSH failures have different wording for different readers (SEC-13).

### Storage format and migrations

Give the store the only writable connection. Keep cross-table writes in one transaction.
Clients with table handles cannot start transactions.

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
  `framework/protocol/` and update `../spec/interfaces/daemon-api.md` and its
  [types](../spec/interfaces/daemon-api-types.md).
- To change **a table or a stored value**, follow the [compatibility review](../engineering.md#compatibility-contracts).
  Update `../spec/interfaces/storage.md`. For a format change, follow STORE-15.
- Add **each new lock** to the order above.

Choose [scenarios by behavior](../quality/testing.md#where-a-test-goes). For message delivery, use
the [typing checks](../spec/messaging.md#typing-checks).
