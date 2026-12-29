# Migration

## Guide

The migration island moves a workspace from Facade Extension 0.1.5 to 0.1.6. In 0.1.5 every agent ran in a
background supervisor of the legacy implementation, one per Facade home, which marked each agent with its workspace;
0.1.6 runs agents in Facade Framework alone. As a window activates, this island finds the 0.1.5 workspace the window
continues, stops that workspace's legacy agents and confirms each exit, keeps its Pins for Pin restoration, resumes
the stopped sessions through Facade Framework, and logs each stop, resume, start and failure. It talks to the
released supervisor only in its published protocol and never starts it. It is an island of its own because it has
its own code, its own record and a peer no other island talks to, and it retires with the last workspace of 0.1.5.

Its files: `extension/vscode/src/host/implementation.ts`, `extension/vscode/src/host/legacyCutover.ts`,
`extension/vscode/src/host/legacyPins.ts`, `extension/vscode/src/host/migration/supervisor.ts`, `extension/vscode/src/host/pins.ts` and
`extension/vscode/src/base/ptydRegistry.ts`. What it does for a window is in [window](../spec/window.md),
[WIN-22](../spec/window.md) to [WIN-30](../spec/window.md).

```mermaid
sequenceDiagram
    participant R as root
    participant M as Migration
    participant C as Window Component
    participant S as 0.1.5 supervisors
    participant A as Workspace agents
    R->>M: legacyPredecessor
    M->>C: facade.window.identity
    M-->>R: the 0.1.5 workspace key, if any
    Note over R: Facade Framework connected
    R->>M: stopLegacyAgents
    M->>S: hello, list
    M->>M: copy the workspace's Pins into legacy-cutover.json
    M->>S: claim, terminate each agent
    M->>S: hello, list again: confirm each exit
    Note over M: the engine introduction, once per Facade home
    Note over A: the roster opens; Pin restoration asks legacyPinMigration for the carried Pins
    R->>M: resume
    M->>A: resume each stopped session
    Note over M: the log names each resume, start and failure
```

### What it owns

- Finding the 0.1.5 workspace a window continues (`legacyPredecessor`).
- `legacy-cutover.json` in the extension folder: every legacy agent it saw, with its supervisor, process and session,
  the stops it asked for and the exits it confirmed; each workspace's frozen Pins and the entries it could not read;
  and each carried Pin's shared recovery.
- The client of the legacy supervisor's protocol, versions 8 to 17 (`PtydClient`), and the discovery of its
  listeners (`releasedPtydSockets`, the registry under `ptyd/sockets/`).
- The reading of 0.1.5's saved Pins, `facade.pins` in `workspaces/<key>/workspace-state.json` (`readLegacyPins`).
- The home-wide engine announcement, and the log lines of each stop, resume, start and failure.

### Boundaries

It never does these:

- Start a supervisor, or write the supervisor's registry, sockets or workspace files.
- Stop an agent of another workspace, or at a supervisor whose listener it has not verified.
- Resume a session before its legacy agent's exit is confirmed.
- Restore a Pin itself: Pin restoration does ([AGENT-31](../spec/workspace-agents.md),
  [AGENT-33](../spec/workspace-agents.md)), asking this island when a carried Pin may go on.
- Read or change Facade Framework's store: its resumes go through the window's connection.

### Who it talks to

| Who | How | Defined in |
| --- | --- | --- |
| The root | `legacyPredecessor` before Facade Framework starts; `stopLegacyAgents` once connected; `legacyPinMigration` handed to the workspace; the returned `resume` once the Pins are restored | [Interface](#interface) |
| Roster and Pins, Pin recovery | `LegacyMigrationSource`, `LegacyPinMigration`, `readLegacyPins`, `legacyStateFile`, the Pin types | [Interface](#interface) |
| The Window Component | `facade.window.identity`, for the window's identity | [Window Component](window-component.md) |
| Local Window Component's records | `nextOwnerClaim`, to claim the workspace at the supervisor | [Window Component](window-component.md) |
| The legacy supervisors | Their sockets in `/tmp/facade-ptyd-<uid>/`, or named pipes on Windows: `hello`, `list`, `claim`, `terminate` | [How it works](#how-it-works) |
| Facade Framework | `agent.resume` of a saved session, through the root's `resume` | [Facade Framework interface](../spec/interfaces/framework.md) |

### How it works

| File | What it does |
| --- | --- |
| `host/implementation.ts` | `legacyPredecessor`, `folderlessOwner`; `stopLegacyAgents` and the engine introduction; `resumeStopped`. |
| `host/legacyCutover.ts` | `stopLegacyRuns`: the scan, the frozen Pins, the stops, the confirmations. `legacyPinMigration`: when a carried Pin may be restored. The record, `legacy-cutover.json`. |
| `host/migration/supervisor.ts` | `PtydClient`: one connection to a supervisor, its hello and requests; the socket names; the listener lock. |
| `host/legacyPins.ts` | `readLegacyPins`, `legacyStateFile`, the legacy Pin and migration types. |
| `host/pins.ts` | `isPin`: the shape of a 0.1.5 Pin. |
| `base/ptydRegistry.ts` | `ptydRecords`: where the supervisor's registry is. |

**Which workspace** (`legacyPredecessor`). The window asks the Window Component for its identity, then
`resolveWorkspaceRecord` of the URI ledger for the key its identity was handed over, else the key bound to its
workspace's URI. A window without a folder takes the key of the window record `windows/<hash of the token>.json` that
names no folder and its URI, else VS Code's `facade.workspaceKey`, else `facade.orchestratorEmptyWorkspaceKey`.

**The scan** (`inventory`, `open`). Every supervisor of the home is a candidate: each record in `ptyd/sockets/`, the
socket name of each protocol from 8 to 17 for the home, the released 0.1.5 listeners found by name with their build,
and the sockets of agents recorded before. Each is joined only where its socket is this user's (on macOS and Linux,
in a folder this user alone can open) and its hello names the expected protocol. A released one is
also verified by its listener lock, which holds its PID, or by its registry record. Its `list` gives every agent with
its workspace key, process, folder and session.

**The stop** (`stopLegacyRuns`, `stopAt`), under `legacy-cutover.json`'s lock, waiting up to 16 seconds for it:

1. Reconcile what each supervisor lists with the record (`reconcile`). An agent is confirmed exited where the
   supervisor lists it exited, its process is gone or another process holds its PID, or a queued protocol-17 agent
   left its supervisor's list.
2. Where an agent of this workspace still runs, copy the workspace's Pins into the record, once; a Pin without a
   session takes the session of the one agent it holds.
3. At each verified protocol-17 supervisor with such agents, send `claim` with the workspace's next claim, then, for
   each agent, record the stop and send `terminate` with a 2-second grace. A supervisor of another protocol is only
   noted in the log.
4. Scan and reconcile again. Each agent now confirmed is stopped, with its CLI, folder, session, Pin and name; each asked
   but not confirmed is unconfirmed, its session fenced.

**The resume** (`resumeStopped`), once the workspace's Pins are restored: a pinned agent is left to its Pin, once per
Pin, and the log names one whose Pin did not restore; any other is resumed as a saved session of this machine; one
without a session, or whose session Facade Framework answers is gone, starts again with its CLI, in its folder, with
its name. A resumed session gets the name it had in 0.1.5. The first migrating window claims the Rust engine
announcement in the cutover journal, even with no live agents. The log names each resume, start and failure; no
notification sums them up.

**A carried Pin** (`legacyPinMigration`). Pin restoration asks `recover` for each 0.1.5 Pin with a saved session; for
one without, it asks `held` and starts the Pin again itself once no legacy agent may hold it. The key includes the environment, CLI, built-in type, folder and session. Where the record already
holds the key's Facade Framework agent, the Pin takes it. Where a legacy agent that may hold the session still
runs, its exit is unconfirmed, or a supervisor could not be read, the answer is `deferred`. Pin restoration asks
again later. Otherwise the recovery takes the lock
`claims/legacy-pin-<hash of the key>` in the extension folder, notes in the record that a resume is under way, lets
Pin restoration resume, and records the agent it got, so that every window and every Pin of that key gets the same
agent. A stopped run with session metadata can still be resumed when its old Pin lacks a saved session.

## Reference

### Interface

| File | Name | Granted to |
| --- | --- | --- |
| `host/implementation.ts` | `legacyPredecessor`, `stopLegacyAgents` | Root |
| `host/legacyCutover.ts` | `legacyPinMigration` | Root |
| `host/legacyPins.ts` | `LegacyMigrationSource` | Root, Roster and Pins |
| `host/legacyPins.ts` | `LEGACY_STATE_FILE`, `LegacyPinMigration`, `LegacySessionPin`, `isFrameworkPin`, `isLegacySessionPin`, `isLegacyWorkspaceKey`, `legacyStateFile`, `readLegacyPins` | Roster and Pins |
| `host/legacyPins.ts` | `LegacyResumeAttempt`, `LegacyResumeTarget`, `LegacySessionPin` | Pin recovery |
| `host/legacyPins.ts` | `LegacyPinMigration`, `LegacyResumeTarget`, `LegacySessionPin` | Agent operations |

`stopLegacyAgents(home, predecessor, log)` answers nothing where it stopped nothing and left nothing unconfirmed,
else `{resume(deps)}`, which the root calls once Pin restoration has run, with this machine's ID, a resume of a saved
session, whether an error says that session is gone, a start of a CLI again in a folder with a name, and whether a Pin
now holds an agent. `legacyPinMigration(home, owner)` answers `snapshot()`, the frozen Pins, `held(pin)`, whether a
legacy agent may still hold a Pin, and `recover(...)`, whose outcome is `confirmed` with an agent reference, `skipped`
for a Pin without a saved session, `deferred` or `unconfirmed`.

The supervisor's requests this island sends:

| Request | Arguments | Answer | When |
| --- | --- | --- | --- |
| `hello` | `protocol` | `protocol`, `pid`, `build` | Every connection |
| `list` | None, so that agents hidden while their exit is uncertain are listed too | Every agent: `run`, `owner`, `pid`, `cwd`, `startedAt`, `exited`, `uncertain`, `meta` | Every scan |
| `claim` | The workspace's next claim | Nothing | Before the stops |
| `terminate` | `run`, `graceMs` 2000 | `terminated`, `already_exited`, `unconfirmed` or `failed` | Each stop |

Each request waits 2 seconds for its answer, `claim` and `terminate` 8 seconds.

`legacy-cutover.json`, version 1:

| Field | Holds |
| --- | --- |
| `runs` | Each legacy agent seen: its supervisor's socket and protocol, `run`, `owner`, `pid` and its process's start, the supervisor's incarnation, its identity (CLI, folder, session, Pin, name), `stop` (`requested` or `confirmed`) |
| `snapshots` | Each workspace's frozen Pins, by workspace key |
| `unrecognizedPins` | Each workspace's saved entries that are not a Pin, kept as they were |
| `recoveries` | Each carried Pin's shared recovery: a resume under way, its attempt, and the agent it got |

### Invariants

- One workspace per window: no agent of another workspace is asked to stop.
- A stop is recorded before it is asked for, and an exit is confirmed only on evidence.
- A session is resumed only after its legacy agent's exit is confirmed: no conversation runs twice.
- The Pins are frozen before the first stop, so that an open 0.1.5 window cannot drop one.
- The record is written whole under its lock, and only what changed is written.
- One recovery per key, whichever window and Pin finish it.

### Change guide

- **Files.** The table in [How it works](#how-it-works). The record's owner is this island; the files of 0.1.5 it
  reads are [DATA-9](../spec/interfaces/storage.md)'s.
- **Behavior.** [window](../spec/window.md), [WIN-22](../spec/window.md) to [WIN-30](../spec/window.md); Pin restoration
  is [AGENT-31 to AGENT-33](../spec/workspace-agents.md).
- **Tests.** `npm test` from `extension/vscode/`: `host.legacyCutover.test.ts`, `legacySupervisor.test.ts`,
  `host.legacyPinRecovery.test.ts`, with fake supervisors. The `cutover-exited`, `cutover-live`, `cutover-uncertain`,
  `cutover-two-windows`, `cutover-prior-owner` and `cutover-separate-workspaces` journeys of `npm run test:integration`
  need the published 0.1.5 pair in `FACADE_IT_RELEASED` and the candidate pair in `FACADE_IT_CURRENT`.
- **Compatibility.** The supervisor's protocol is frozen with 0.1.5: this island may only read it as it is.

Read the code in this order:

1. `host/implementation.ts`: `legacyPredecessor`, `stopLegacyAgents`, `resumeStopped`.
2. `host/legacyCutover.ts`: `stopLegacyRuns`, `reconcile`, `stopAt`, then `legacyPinMigration`.
3. `host/migration/supervisor.ts`: `PtydClient.join`, `releasedPtydSockets`.

### Pitfalls

- A failure to stop is never a failed start: `stopLegacyAgents` logs it and the window starts without the upgrade.
  A damaged `legacy-cutover.json` therefore also skips the upgrade, and the log says why.
- A queued agent of protocol 17 has PID 0 until its process starts; only its own supervisor's list settles it.
- The released supervisor's socket name holds a build hash of its installation; discovery reads the names in the
  socket folder or the pipe namespace, so a listener without a registry entry is still found.
- The `conversations` request is in the client's types and tested, but nothing in 0.1.6 sends it.
- Comments and some names say `cutover`, `ptyd` and `migration`; in what a person reads, the words are the upgrade
  from 0.1.5 and the legacy implementation.
