# Workspace agents

## Guide

Workspace agents is the island that joins Facade Framework's agents to one workspace. It keeps the workspace's
roster and Pins on disk, turns each record of the agents watch into a card's facts, carries out a window's start,
resume, stop, rename, Pin and Unpin of one agent, and restores the workspace's Pins when a window opens, the Pins
carried from 0.1.5 included. Its behavior is [workspace agents](../spec/workspace-agents.md) (AGENT-n) and its files
are [storage](../spec/interfaces/storage.md) (DATA-n). It is an island of its own because it is the one place that
writes what a workspace remembers: the panel, the pickers and the agent tabs show agents, and this island decides which
belong to the workspace and which come back.

It has three parts, as `extension/vscode/islands.json` names them:

| Part | Files (`extension/vscode/src/`) | Holds |
| --- | --- | --- |
| Roster and Pins | `host/framework/workspace.ts`, `record/workspace.ts` | The workspace's key and folder, the URI ledger, the roster file and its watch, the Pin restore round, the carried Pins file |
| Agent operations | `host/framework/agents.ts`, `host/framework/agentFacts.ts` | The agents watch's records, the cards' facts, the start, resume, stop, rename, Pin and Unpin of one agent, the crash notification |
| Pin recovery | `host/framework/pinRestore.ts`, `host/framework/legacyRecovery.ts`, `host/editorEnvironment.ts` | The order of a Pin's restoration, and the proof a carried 0.1.5 Pin needs |

```mermaid
flowchart LR
    root["Root: activateFramework"] --> ops["Agent operations<br/>FrameworkAgents"]
    ops <--> roster["Roster and Pins<br/>FrameworkWorkspace"]
    ops --> recovery["Pin recovery<br/>restoreFrameworkPins, recoverLegacyPin"]
    ops <-->|"calls and the agents watch"| link["Facade Framework connection<br/>FrameworkLink"]
    ops <-->|"tabs, marks, renames"| tabs["Terminal view<br/>FrameworkTerminals"]
    panel["Panel and pickers"] -->|"list, open, stop, rename, setPinned"| ops
    roster -->|"0.1.5 Pins"| migration["migration<br/>legacyPinMigration, readLegacyPins"]
    roster --> disk[("extension/ in the Facade home")]
```

### What it owns

- The roster of each workspace and its Pins, in `workspaces/<key>/orchestrator-workspace.json`, with its lock and its
  watch: the only writer of either (DATA-4).
- The workspace's key and folder and the URI ledger, `workspace-uris.json` (DATA-2, DATA-3).
- The Pin restore round, `orchestrator-pin-restore.json`, and the carried Pins, `orchestrator-legacy-pins.json`
  (DATA-5, DATA-6).
- In memory: every record of the agents watch, by machine; the cards' facts it makes from them; the start settings of
  this window's starts, until their agents leave; the agents whose tabs it opened, by the start time of their run.
- The words of its own notifications: a crash, a Pin restoration's failure, a removed Pin, and the failures of a tab's
  Pin, Unpin or rename (AGENT-n).

### Boundaries

It never does these:

- Start, stop or resume an agent without a person's action or a Pin: no restart of a crashed agent, no retry loop.
- Call `agent.remove`, or delete a worktree, a session or a record of Facade Framework's.
- Draw a card, a picker or a tab: the panel draws the facts it gives, the pickers send the person's choices to it,
  and Terminal view opens, marks and closes the tabs it asks for.
- Decide which cards a filter shows: it gives each card its folder and `pin`, and the panel's model applies Auto.
- Read or write `facade.json`, but for the one read of an entry's `type` that a carried 0.1.5 Pin needs
  (`legacyRecovery.ts` `verifyBuiltIn`).
- Stop 0.1.5's agents or read its supervisors: the upgrade from 0.1.5 is the migration island's.
- Keep anything in VS Code's workspace state but a window without a folder's key.

### Who it talks to

| Who | How | Where it is defined |
| --- | --- | --- |
| Root, `host/framework/index.ts` `activateFramework` | Opens the workspace with `openFrameworkWorkspace`, makes `FrameworkAgents` with the link, the terminals and the workspace, then calls `loadWorkspace`, `restorePins` and `recheckLegacyPins`, and waits for `pendingPinRecovery` as the window closes | [Interface](#interface) |
| Facade Framework connection | `FrameworkLink`: `agent.start`, `agent.resume`, `agent.stop`, `agent.rename`, `agent.inspect`, `agent.screen`, `agent.list`, `agent.resume_list`, `daemon.status`, and `watch agents` | [framework calls](../spec/interfaces/framework.md); [framework connection](framework-connection.md) |
| Terminal view | `FrameworkTerminals`: opens, reveals, binds, renames, marks and closes an agent's tab; tells of a tab's pin and the close of a marked tab | [terminal view](terminal-view.md) |
| Panel and pickers | Uses `FrameworkAgents` as the `Agents` port and the card actions: `list`, `get`, `onDidChange`, `open`, `stop`, `rename`, `setPinned`, `pins`, `reorderPins`, `title`; gives back `shownInThisWorkspace` | [panel and pickers](panel-and-pickers.md) |
| migration | Its `legacyPinMigration` answers a carried Pin's shared recovery; this island reads 0.1.5's Pins with `readLegacyPins`; migration uses `resolveWorkspaceRecord` | [migration](migration.md) |
| Local Window Component | `legacyWindowInstance`: the token of the window's 0.1.5 instance, for a window without a folder | [window component](window-component.md) |
| VS Code | Workspace state, notifications, a read-only document for View Output | - |

#### Depends on

- Shared modules: `base/lock.ts` for the file locks, `base/files.ts` for whole-file writes and folder comparison,
  `base/system.ts` for process start times, `base/jsonc.ts` to read `facade.json` for a carried Pin,
  `host/notify.ts` for notifications, `ui/presentation.ts` `agentTarget` for an agent's name in a notification, and
  `core/ports.ts` for the card facts and Pin types.
- The generated `base/frameworkProtocol.ts` for the Daemon API's types.

### How it works

| File | What it does |
| --- | --- |
| `record/workspace.ts` | Resolves a workspace URI to its key and folder through the URI ledger, writes `identity.json`, and binds the URI in the ledger |
| `host/framework/workspace.ts` | `openFrameworkWorkspace` finds the key and the 0.1.5 workspace a window takes Pins from; `FrameworkWorkspace` reads, edits and watches the roster, keeps members and Pins, imports and converts carried Pins; `PinRestoreRound` shares one restoration among the workspace's windows |
| `host/framework/agentFacts.ts` | `agentFacts` turns an agents-watch record into a card's facts, with its Facade result's summary; `agentKey` names an agent `<machine ID>/<number>` |
| `host/framework/agents.ts` | `FrameworkAgents` keeps the watch's records, renders the cards, and carries out each operation on one agent, the crash notification and the restoration of Pins |
| `host/framework/pinRestore.ts` | `restoreFrameworkPins` takes each Pin through look-up, then take, resume, resume of its session or restart, with the lost-answer check |
| `host/framework/legacyRecovery.ts` | `recoverLegacyPin` finds or resumes the agent of a carried Pin and proves it is the Pin's |
| `host/editorEnvironment.ts` | `editorEnvironment`: the window's environment, `local` or the remote's kind, as 0.1.5 recorded it |

**A window opens.** Root calls `openFrameworkWorkspace`, which resolves the key, makes the roster where there is none
and binds the URI, then `FrameworkWorkspace` starts its watch and joins the Pin restore round. `FrameworkAgents`
watches `agents`; `loadWorkspace` waits for the first snapshot and the import of the workspace's 0.1.5 Pins, then
reconciles the roster with the records. Root then calls `restorePins`: inside the round's lock, the window that
performs it runs `restoreFrameworkPins` and then the carried Pins, and saves the failures in the round; every window
then opens its running pinned agents' tabs, and reports the failures where it performed the round.

**A record changes.** Each snapshot and change of the agents watch updates the records by machine. `reconcile`
drops members whose machine's complete list lost them, and saves a
pinned agent's name and session in its Pin; a change that does neither, as most do, takes no lock and reads no file
([AGENT-1](../spec/workspace-agents.md)). `render` makes the cards from the running managed records, keeping each
card whose record, machine, reach and Pin are the same (`CardSource`), closes the
tabs of agents that ended or ran again, keeps each tab's mark in step with its Pin, titles the tabs again only as a
name, a reference or the cards change, and fires one change per card that changed. A
`crashed` end of an agent that Auto shows becomes the crash notification.

**A person acts.** A start or resume goes to Facade Framework, then `show` adds the agent to the roster and opens
its tab. A stop goes to Facade Framework and, once confirmed, removes the Pin. A Pin or Unpin edits the roster under
its lock and shows the tab as a click on its card does. Every edit of the roster is one read and one write under the
lock, and every window's watch takes the result.

## Reference

### Interface

Exports other islands use, from `extension/vscode/islands.json` `interfaces`:

| Export | File | Used by | What it is |
| --- | --- | --- | --- |
| `openFrameworkWorkspace` | `host/framework/workspace.ts` | Root | Opens the window's workspace: key, roster, watch, restore round |
| `FrameworkAgents` | `host/framework/agents.ts` | Root, and through it Panel and pickers | The agents of the window and every operation on one; its constructor takes `AgentDeps` |
| `agentKey` | `host/framework/agentFacts.ts` | Root | `<machine ID>/<agent number>`, the key of a card, a Pin and a tab |
| `resolveWorkspaceRecord` | `record/workspace.ts` | migration (`host/implementation.ts`) | The key a URI resolves to, without writing |

Between the island's own parts: `FrameworkWorkspace` and `WorkspacePinFailure` (Roster and Pins to Agent operations);
`restoreFrameworkPins`, `recoverLegacyPin`, `matchesLegacyPin`, `confirmsLegacyResume`, `verifyLegacyRestart` and
`LegacySessionGone` (Pin recovery to Agent operations).

`FrameworkAgents` as other islands see it:

| Member | Does |
| --- | --- |
| `loadWorkspace()` | Waits for the roster's 0.1.5 import and the first snapshot; answers whether the import is done |
| `list()`, `get(run)`, `onDidChange` | The cards' facts and their changes: `added`, `removed`, `lifecycle`, `renamed`, `reported` |
| `start(args, onStarted?)` | A person's start (AGENT-4). Migration passes a callback to capture the accepted agent address |
| `resume(candidate)` | A person's resume (AGENT-6) |
| `open(run)` | Opens a running agent's tab; adds nothing to the roster |
| `stop(run)`, `rename(run, name)`, `setPinned(run, pinned)` | AGENT-12, AGENT-10, AGENT-17 |
| `pins()`, `reorderPins(ids)` | The roster's Pins in order; Move Up and Move Down |
| `title(run)` | The title the agent's CLI set, read with `agent.inspect` for the details |
| `restorePins()`, `recheckLegacyPins()`, `pendingPinRecovery()` | Pin restoration (AGENT-23 to AGENT-33) |

### Invariants

- Only this island writes the roster, the restore round and the carried Pins file, and each write is one read and one
  whole-file write under the file's lock.
- An agent is named by its machine ID and number everywhere in the island; a name never selects an agent.
- `render` makes cards from the agents watch alone, and only for running managed agents.
- A Pin restoration runs once per opening of the workspace, in one window, inside the round's lock.
- Only the person's Stop Agent, an Unpin, a missing session and a removed record remove a Pin.

### Change guide

- **Files.** The three parts above; their behavior is [workspace agents](../spec/workspace-agents.md), their files
  [storage](../spec/interfaces/storage.md). A stored field changes with the compatibility review in
  [engineering](engineering.md).
- **Tests.** `npm test` from `extension/vscode/` runs `host.frameworkWorkspace.test.ts`, `host.frameworkAgentPins.test.ts`,
  `host.frameworkAgentReports.test.ts`, `frameworkTerminals.test.ts` (Pin recovery), `record.workspace.test.ts`, `host.legacyPinRecovery.test.ts` and
  `host.legacyCutover.test.ts`; the editor journeys are `src/test/integration/framework.it.ts`, `journey.it.ts` and
  `frameworkMultiWindow.ts`.
- **Docs.** The two pages above, and [terminals](../spec/terminals.md) where a change reaches a tab.

Read the code in this order:

1. `host/framework/index.ts` `activateFramework`: how the island is made and when it is called.
2. `host/framework/workspace.ts`: `openFrameworkWorkspace`, `FrameworkWorkspace.edit`, `show`, `reconcile`, `savePin`,
   `removePin`, `replacePin`, then `PinRestoreRound`.
3. `host/framework/agents.ts`: the constructor's watch, `snapshot`, `change`, `reconcile`, `render`, then `start`,
   `show`, `stopReference`, `setPinned`, `restorePins` and `recoverPins`.
4. `host/framework/pinRestore.ts`: `restoreFrameworkPins`, `resumePin`.
5. `host/framework/legacyRecovery.ts` and `FrameworkAgents.recoverLegacyPins`, for carried Pins.

### Pitfalls

- `AgentDeps.locations` is passed by root and never read by `FrameworkAgents`.
- `FrameworkAgents.records` and `watchedRecords` differ: `records` also holds what `agent.inspect` answered, while
  cards come from `watchedRecords` alone. A record read for a Pin's restoration makes no card.
- `render` closes a tab whose run started again (`started_at` changed), so a resume opens a new tab rather than
  keeping the old one.
- `FrameworkWorkspace.edit` writes only when the JSON changed, and fires a change only when the saved roster differs
  from the one the window holds; an edit that changes nothing is free.
- While the carried Pins file cannot be read, `FrameworkWorkspace.loadLocalPins` imports nothing and answers the
  roster's saved `imported`, so a roster whose 0.1.5 import never finished keeps every member.
- `legacyRecovery.ts` throws plain `Error`s for its own refusals, which the window only logs, and lets Facade
  Framework's `DaemonError`s through, which it notifies (`FrameworkAgents.recoverLegacyPins`).
