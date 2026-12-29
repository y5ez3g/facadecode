# Storage

## Guide

Facade Extension keeps what a workspace remembers in files of the Facade home, and what one window remembers in
VS Code's workspace state. This document is their contract: the extension folder and how its files are written and
locked, the workspace's key, the URI ledger, the roster, the Pin restore round, the carried Pins, every key of the
workspace state, the ownership claims, the Window Component's own files, and what the records of 0.1.5 are read for.
What the records mean is in the behavior specs, mainly [workspace agents](../workspace-agents.md),
[terminals](../terminals.md), [pickers](../pickers.md) and [window](../window.md). A newer build reads every format
here, so a change to one is a change of a published contract.

```mermaid
flowchart TD
  H["Facade home"] --> S["facade.json, framework/: Facade Framework's"]
  H --> E["extension/"]
  E --> U["workspace-uris.json: the URI ledger"]
  E --> W["workspaces/KEY/"]
  W --> I["identity.json"]
  W --> R["orchestrator-workspace.json: the roster"]
  W --> P["orchestrator-pin-restore.json: the Pin restore round"]
  W --> L["orchestrator-legacy-pins.json: Pins carried from 0.1.5"]
  W --> O["workspace-state.json: 0.1.5's, read"]
  E --> C["claims/: ownership claims"]
  E --> X["legacy-cutover.json: the upgrade from 0.1.5"]
  E --> V["windows/, ptyd/: 0.1.5's, read"]
```

Every window that uses the Facade home reads and writes these files, each change under the lock of the file it
changes, so the windows of one workspace share one roster. VS Code's workspace state belongs to one window's workspace
in one editor profile. It keeps the panel's filter, card and folder orders, selection and the places of agent tabs.

### Rules

1. **DATA-1** Facade Extension keeps its files in `extension/` in the Facade home, beside Facade Framework's
   ([STORE-1](../../../framework/spec/interfaces/storage.md)): `~/.facade/extension` unless `FACADE_HOME` or
   **Facade Code: Home** names another home ([WIN-4](../window.md)). Each file is JSON, written whole as a new copy that is
   then renamed over the old one, so that a reader never sees half a write. On macOS and Linux a file it makes is
   readable by its user alone.
2. **DATA-2** Each workspace has a folder `workspaces/<key>/`, its key 16 hexadecimal digits. The key is the one the
   URI ledger binds to the workspace's URI, the URI of its workspace file or else of its first folder. A window without
   a folder takes the key VS Code keeps in its workspace state, so that it finds its roster after a reload. A
   workspace that has neither takes the first 16 digits of the SHA-256 of its URI, hashed again with that key while
   another URI owns it. A folder made for a key holds `identity.json`, the URI it was made for.
3. **DATA-3** The URI ledger, `workspace-uris.json` version 1, binds each workspace URI to its key and each key to its
   URI. A window with a folder or a workspace file adds its binding as it opens, under the ledger's lock, and a key
   never passes to another URI unless a window of the key's URI is proven to have moved. A window without a folder
   adds nothing: its URI changes with each session.
4. **DATA-4** The roster, `workspaces/<key>/orchestrator-workspace.json` version 1, holds the workspace's members, its
   Pins in their order, the agents an earlier build hid, and the progress of its import from 0.1.5. Every window of
   the workspace changes it under its lock, waiting up to 5 seconds for another window.
5. **DATA-5** The Pin restore round, `workspaces/<key>/orchestrator-pin-restore.json`, holds the round's ID, each
   window of it and, once the round is done, its failures. A window adds itself as it opens and removes itself as it
   closes; one lock guards each change and another is held for the whole restoration.
6. **DATA-6** The carried Pins, `workspaces/<key>/orchestrator-legacy-pins.json` version 1, hold the workspace's 0.1.5
   Pins that wait for their agents, with each one's attempts, restarts, reports, conversions and removals, and the 0.1.5
   entries this build cannot read, kept as they were. They change under the roster's lock, and a Pin leaves them once
   the roster holds its conversion.
7. **DATA-7** VS Code's workspace state keeps the panel's card and project orders, filter and selection, each
   agent tab's place, and a window without a folder's key. New Agent leaves earlier builds' defaults untouched
   (PICK-23).
8. **DATA-8** An ownership claim, `claims/<SHA-256 of the owner>.json`, gives an owner's latest activation the next
   generation and a random token, so that an earlier activation's claim no longer counts. Its owners are a window's
   terminal registrations and the workspaces whose 0.1.5 agents the upgrade stops.
9. **DATA-9** Facade Extension reads 0.1.5's records and never writes them: a workspace's `workspace-state.json` for
   its Pins, `windows/<hash>.json` for the workspace key of a window that changed its URI or has no folder, and
   `ptyd/sockets/` for the 0.1.5 agents to stop ([WIN-24](../window.md)).
10. **DATA-10** The upgrade from 0.1.5 keeps its journal, `legacy-cutover.json` version 1: the 0.1.5 agents it stopped,
    each workspace's Pins as they were before the stop, and each carried Pin's shared recovery, under its lock.
11. **DATA-11** The Window Component keeps three files outside the Facade home: `handover.json` and `terminals.json`
    in the log folder VS Code gives it for the window, and `home.json` in its global storage on this computer.
12. **DATA-12** Facade Extension never rewrites a record it cannot read. A damaged roster or Pin restore round stops
    the window's start with words that name the file ([WIN-16](../window.md)), and a damaged URI ledger stops it with
    `Invalid workspace URI ownership record.`, which names none ([WIN-15](../window.md)); a damaged carried-Pins
    file, window record or `identity.json` supplies nothing; a stored panel preference this build cannot read is
    ignored with one line in the log.

### The extension folder

Paths are inside the Facade home's `extension/` unless they say otherwise. A lock is `<file>.lock`.

| Path | Holds | Written by | Format | Lock | Kept |
| --- | --- | --- | --- | --- | --- |
| `workspace-uris.json` | The URI ledger | Each window with a folder or a workspace file, as it opens | `version` 1 | `workspace-uris.json.lock` | Always; a key stays its URI's |
| `workspaces/<key>/identity.json` | `{"workspace": "<URI>"}`, the URI the folder was made for | The window that made the folder | No version | None | Always |
| `workspaces/<key>/orchestrator-workspace.json` | The roster | Every window of the workspace | `version` 1 | `orchestrator-workspace.json.lock` | Always; members and Pins come and go (AGENT-3, AGENT-21) |
| `workspaces/<key>/orchestrator-pin-restore.json` | The Pin restore round | Every window of the workspace | No version | `orchestrator-pin-restore.json.lock`; `orchestrator-pin-restore.lock` during a restoration | Always; a new round replaces the last |
| `workspaces/<key>/orchestrator-legacy-pins.json` | Pins carried from 0.1.5 | The workspace's first opening of 0.1.6, then Pin restoration | `version` 1 | The roster's | Always; a converted Pin leaves it |
| `claims/<SHA-256 of the owner>.json` | An owner's latest claim | The Window Component's terminal owner; the upgrade from 0.1.5 | No version | Its own `.lock` | Always |
| `claims/legacy-pin-<key>.lock` | Held while a carried Pin is recovered | Pin restoration | - | - | Removed when let go |
| `legacy-cutover.json` | The upgrade's journal | The upgrade from 0.1.5 and carried Pins' restoration | `version` 1 | `legacy-cutover.json.lock` | Always |
| `workspaces/<key>/workspace-state.json` | 0.1.5's workspace state | 0.1.5 | - | - | Read only |
| `windows/<hash>.json` | A 0.1.5 window's workspace key | 0.1.5 | - | - | Read only |
| `ptyd/sockets/*.json` | 0.1.5's supervisors | 0.1.5 | - | - | Read only |

A write goes to a hidden copy beside the file, `.<name>.<process ID>-<time>.next`, which is flushed to disk and then
renamed over the file. A lock file holds its holder's process ID and start time. Another process waits for it, and
takes it over only once its holder has exited; the roster's wait ends after 5 seconds with the words
`another window is updating this workspace. Try again`.

### The roster

| Field | Holds |
| --- | --- |
| `version` | 1 |
| `members` | The workspace's agents ([AGENT-2](../workspace-agents.md)), each `{"machine_id", "agent_id"}` |
| `pins` | The Pins, in their order: the fields below |
| `hidden` | Agents an earlier build hid, as `members`; this build adds none, and a start or resume of one takes it out |
| `imported` | Whether the workspace's 0.1.5 members are imported; until then no member is dropped |
| `importedPins` | Whether the workspace's 0.1.5 Pins were read |
| `legacyWorkspaceKey` | The 0.1.5 workspace key whose Pins this roster takes, where one was proven |

| Pin field | Holds |
| --- | --- |
| `id` | `pin-` and 32 hexadecimal digits; a carried Pin keeps its 0.1.5 ID |
| `machine_id`, `agent` | The agent's machine ID and number, such as `a3` |
| `location` | The card's location, `<machine ID>:<folder>`, or the folder |
| `cwd` | The agent's folder |
| `name` | The agent's name |
| `conversation.environment` | `machine:<machine ID>`; a carried Pin's was `local` or the remote's kind |
| `conversation.cli` | The CLI's entry key |
| `conversation.sessionId` | The CLI's session, once reported |
| `conversation.builtIn` | The built-in type 0.1.5 recorded for an added entry ([AGENT-32](../workspace-agents.md)) |
| `launch` | `{"args", "model", "effort"}` of a start in this window ([AGENT-19](../workspace-agents.md)) |
| `restartAttempt` | The request ID of a restart not yet confirmed, `start-<Unix time in milliseconds>-<32 hexadecimal digits>`; an earlier build's, `start-` and 32 hexadecimal digits, has no time ([AGENT-26](../workspace-agents.md)) |

```json
{"version":1,"members":[{"machine_id":"0f12abcd-…","agent_id":"a3"}],
 "pins":[{"id":"pin-5d1e…","machine_id":"0f12abcd-…","agent":"a3","location":"0f12abcd-…:/work/shop","cwd":"/work/shop",
 "name":"Ada","launch":{"args":[],"model":"gpt-5","effort":"high"},
 "conversation":{"environment":"machine:0f12abcd-…","cli":"codex","sessionId":"019a…"}}],
 "hidden":[],"imported":true,"importedPins":true}
```

### The Pin restore round

| Field | Holds |
| --- | --- |
| `generation` | The round's random ID |
| `activations` | Each window of the round: a random ID, its extension host's process ID and that process's start time |
| `failures` | Once the round is done: each failed Pin's ID, its agent's reference and the reason ([AGENT-28](../workspace-agents.md)) |

A window that opens keeps the round while one of its windows still runs, its process ID alive with the same start
time; otherwise it starts a round with a new `generation`. A window that joins a done round takes its `failures`.

### The carried Pins

| Field | Holds |
| --- | --- |
| `version` | 1 |
| `pending` | The 0.1.5 Pins that wait: as a Pin, without `machine_id` and `agent` |
| `attempts` | The IDs of pending Pins whose resume may be under way |
| `unrecognized` | 0.1.5's Pin entries this build cannot read, as they were |
| `reports` | Each pending Pin whose failure was reported, with its reason |
| `commits` | Each converted Pin's ID with its agent's reference, until the roster holds it |
| `removed` | The IDs of pending Pins unpinned while they waited |
| `restarts` | Each pending Pin without a saved session whose start may be under way, with its request ID ([AGENT-26](../workspace-agents.md)) |

### Workspace state

VS Code keeps these for the window's workspace in one editor profile; two profiles open on one workspace keep two.

| Key | Holds | Rule |
| --- | --- | --- |
| `facade.orchestrator.facade.panel.projects` | Manual order of projects as an array of machine and normalized main-folder keys. Absent until first moved. Later projects append and absent projects keep their slots. Earlier builds ignore this optional key. | VIEW-42 |
| `facade.orchestrator.facade.panel.order` | The cards' order, as `<machine ID>/<agent number>` keys | VIEW-42 |
| `facade.orchestrator.facade.panel.filter` | The filter: none until the person chooses one, for PICK-12's default, Auto with a workspace folder and All without; `{"kind":"auto"}` for Auto; `{"kind":"agents","choices":[]}` for All; the checked locations as `{"kind":"directory","machineId","folder","label"}`; an earlier build's choices, read | [PICK-12](../pickers.md) |
| `facade.orchestrator.facade.panel.selection` | The selected card's key | VIEW-43 |
| `facade.launch.cli` | An earlier build's last CLI. No longer read or written | [PICK-23](../pickers.md) |
| `facade.launch.start` | Left by earlier builds: the last accepted start's machine and folder. Nothing reads or writes it now | [PICK-23](../pickers.md) |
| `facade.orchestrator.launchLocations.<machine ID>` | An earlier build's list of folders. No longer read or written | [PICK-23](../pickers.md) |
| `facade.tabPlaces` | Each running agent's tab place, by key: `{"column": n}` or `"hidden"`; a key leaves with its tab | TAB-36 |
| `facade.reloadedForUpdate` | The version for which the window last asked to reload, so that it asks once per version | [WIN-38](../window.md) |
| `facade.orchestratorEmptyWorkspaceKey` | A window without a folder's key; 0.1.5 wrote it too | DATA-2 |
| `facade.workspaceKey` | 0.1.5's workspace key, read for a window without a folder | DATA-9 |

The panel's keys carry the `facade.orchestrator.` prefix that `activateFramework` adds to the panel's own names
(`facade.panel.order` and the others).

### The Window Component's files

Their behavior is [window](../window.md)'s: WIN-32 for the window's identity, WIN-34 for its stale tabs and WIN-9 for
the Facade home of a remote window.

| File | Where | Holds | Kept |
| --- | --- | --- | --- |
| `handover.json` | The Window Component's log folder for the window | `{"version":1,"token"}`: the window's identity across reloads | As long as VS Code keeps that folder |
| `terminals.json` | The same folder | `{"version":1,"epoch","retired"}`: the agent tabs earlier activations left, by their owner's claim | The same |
| `home.json` | The Window Component's global storage on this computer | `{"home"}`: the Facade home this computer's local windows use | Removed when Facade Code: Home is unset |

### 0.1.5's records

| Record | Read for | By |
| --- | --- | --- |
| `workspaces/<key>/workspace-state.json`, its `facade.pins` | The workspace's Pins, carried into the roster | [WIN-25](../window.md), [AGENT-31](../workspace-agents.md) |
| `windows/<hash>.json`: `key`, `folders`, `at`, `uri` | The 0.1.5 key of a window whose URI changed, or that has no folder, by the window's token | DATA-2, [WIN-23](../window.md) |
| `ptyd/sockets/*.json`; the supervisor sockets in `/tmp/facade-ptyd-<uid>/` on macOS and Linux | The 0.1.5 agents of the workspace, to stop and resume them | [WIN-24](../window.md) |
| VS Code's `facade.workspaceKey`, `facade.orchestratorEmptyWorkspaceKey` | A window without a folder's 0.1.5 key | DATA-2 |

### Retention

| Record | Kept | Removed by |
| --- | --- | --- |
| A workspace's folder and its files | Always | Nothing |
| A roster member | Until Facade Framework no longer has its record | AGENT-3 |
| A Pin | Until AGENT-21 removes it | Unpin, the person's Stop Agent, a missing session, a removed record |
| The Pin restore round | Until a window opens after every window of the round has closed | The next round |
| A carried Pin | Until its conversion is in the roster, or it is unpinned | Pin restoration |
| A URI binding, a claim, the upgrade's journal | Always | Nothing |
| A tab place | While its agent's tab is open or hidden | Its tab's end |
| `home.json` | While Facade Code: Home is set | Its unset |

### Scenarios

- You open a folder for the first time. Its key is hashed from its URI, the ledger binds them, and the folder
  `workspaces/<key>/` gets `identity.json` and an empty roster.
- You open the same folder in a second window. It finds the key in the ledger and shares the roster; your filter and
  card order stay each window's own.
- You pin an agent in one window. The roster is saved under its lock, and the other window shows the Pin.
- You reload a window that has no folder. It finds its key in its workspace state, and with it its roster.
- A disk error prevents the roster from being read. The window reports the file and the operating system’s reason;
  the file stays as it was.
- You upgrade from 0.1.5. The upgrade reads each workspace's `workspace-state.json`, and the roster takes its Pins as
  carried Pins until their agents are back.

### Why it works this way

- Files in the Facade home, not VS Code's workspace state: windows of one workspace in two profiles, or a remote
  window and its local Window Component, share nothing in VS Code, while every window that uses the Facade home reaches
  its files.
- One lock per file, held only for a read and a write, so that two windows never lose each other's change. The lock
  is never taken from a holder that runs, as a slow disk must not let two writers in.
- A whole-file write by rename, so that a reader in another window never sees half a roster.
- A key bound in a ledger rather than a hash alone, so that a key is never taken by another URI, and a URI keeps its
  key whatever window opens it.
- A record that cannot be read stops what needs it and is never rewritten: a guess would lose the person's Pins.

### Not done

- No removal of a workspace's folder, roster or ledger binding, even for a workspace that is gone.
- No migration: every versioned record is version 1, and a reader refuses another version.
- No record of a window: 0.1.6 writes no `windows/<hash>.json`, and reads 0.1.5's.
- No copy of Facade Framework's records: agents, sessions and messages are its own
  ([STORE-1](../../../framework/spec/interfaces/storage.md)).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| DATA-1 | THE extension MUST keep its files in `extension/` in the Facade home, MUST write each one whole to a new file in the same folder, flushed, then renamed over it, and MUST make a new file readable by its user alone on macOS and Linux. | `extension/vscode/src/record/paths.ts` `facadeHome`, `facadeRoot`; `extension/vscode/src/host/service.ts` `activateFacade`; `extension/vscode/src/base/files.ts` `replaceFile` | `extension/vscode/src/test/record.workspace.test.ts` `FACADE_HOME names an absolute folder…` | implemented |
| DATA-2 | WHEN a window opens, THE extension MUST take the workspace's key from the URI ledger's binding of its workspace file's or first folder's URI, ELSE, for a window without a folder, from its workspace state, ELSE from the first 16 hexadecimal digits of the URI's SHA-256, hashed again with the key WHILE another URI owns it; WHEN it makes the key's folder, it MUST write `identity.json` with the URI; a window without a folder MUST save its key in its workspace state. | `extension/vscode/src/record/workspace.ts` `resolveWorkspaceRecord`, `workspaceRecord`, `hashKey`; `extension/vscode/src/host/framework/workspace.ts` `openFrameworkWorkspace` | `extension/vscode/src/test/record.workspace.test.ts` `a workspace's key comes from its URI, the same for every window of it…`, `a window without folders, which starts no agent, keeps no ledger entry for its URI…`, `exact saved URI shares the moved owner in a fresh profile…` | implemented |
| DATA-3 | WHEN a window with a folder or a workspace file opens, THE extension MUST bind its normalized URI (no trailing slash; lower case except on Linux) to its key in `workspace-uris.json` under its lock, MUST move a key to another URI only where that key's own window proved the move, MUST keep a key reserved for its URI, and IF the ledger changed since the key was resolved, THEN MUST fail; a window without a folder MUST NOT write the ledger. | `extension/vscode/src/record/workspace.ts` `keepWorkspaceUri`, `readUris`, `normalizedUri`, `windowKey` | `extension/vscode/src/test/record.workspace.test.ts` `Save As A to B frees A…`, `registration rejects a concurrent binding/move`, `canonical binding wins over a stale kept key and a pre-ledger window token…`, `handover proof and resolution share one snapshot…` | implemented |
| DATA-4 | THE roster MUST be `workspaces/<key>/orchestrator-workspace.json`, version 1, with `members`, `pins`, `hidden`, `imported`, `importedPins` and an optional `legacyWorkspaceKey`; THE extension MUST read and write it under `orchestrator-workspace.json.lock`, and IF the lock is not free within 5 seconds, THEN fail with `another window is updating this workspace. Try again`. | `extension/vscode/src/host/framework/workspace.ts` `ROSTER`, `readRoster`, `withWorkspaceLock`, `FrameworkWorkspace.edit` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `keeps equal numbers distinct and removes records only from an authoritative machine view`, `…falls back and retries a transient roster read…` | implemented |
| DATA-5 | THE Pin restore round MUST be `workspaces/<key>/orchestrator-pin-restore.json` with `generation`, `activations` (`id`, `pid`, `start`) and, once done, `failures` (`id`, `reference`, `reason`); THE extension MUST change it under `orchestrator-pin-restore.json.lock`, MUST hold `orchestrator-pin-restore.lock` for a whole restoration, and WHEN a window closes, MUST remove its activation. | `extension/vscode/src/host/framework/workspace.ts` `PinRestoreRound`, `readRound`, `activationIsLive` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `keeps equal numbers distinct and removes records only from an authoritative machine view` | implemented |
| DATA-6 | THE carried Pins MUST be `workspaces/<key>/orchestrator-legacy-pins.json`, version 1, with `pending`, `attempts`, `unrecognized` and the optional `reports`, `commits`, `removed` and `restarts`; THE extension MUST change them under the roster's lock, MUST keep `unrecognized` as read, and WHEN the roster holds a carried Pin's conversion, MUST remove it from them. | `extension/vscode/src/host/framework/workspace.ts` `LEGACY_PIN_RECOVERY`, `readLegacyPinRecovery`, `FrameworkWorkspace.loadLocalPins`, `FrameworkWorkspace.importLegacyPin`, `FrameworkWorkspace.consumeLegacyPins`, `FrameworkWorkspace.discardLegacyPins` | `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `an unrecognized legacy recovery file leaves ordinary Pins usable and preserves the file`, `an interrupted v1 conversion corroborates a different workspace Pin…` | implemented |
| DATA-7 | THE extension MUST keep in VS Code's workspace state, under the keys of this page's table, the card and project orders, filter and selection, each agent tab's place, and a window without a folder's key, and MUST remove a tab's place when its tab ends. | `extension/vscode/src/host/framework/index.ts` `panelPreferences`; `extension/vscode/src/ui/order.ts` `PanelPrefs`; `extension/vscode/src/host/framework/terminals.ts` `PLACES_KEY`, `FrameworkTerminals.place`; `extension/vscode/src/host/framework/workspace.ts` `openFrameworkWorkspace` | `extension/vscode/src/test/model.test.ts` `…the filter persists per workspace…`; `extension/vscode/src/test/host.frameworkStart.test.ts` `…local and remote starts leave launch preferences untouched` | implemented |
| DATA-8 | WHEN an owner is claimed, THE extension MUST write `claims/<SHA-256 of the owner>.json` with the owner, the next generation and a new random token, under its lock, and MUST NOT lower a generation. | `extension/vscode/src/record/ownership.ts` `nextOwnerClaim`; `extension/vscode/src/host/windowComponent.ts` `optionalTerminalOwner`; `extension/vscode/src/host/legacyCutover.ts` `stopAt` | `extension/vscode/src/test/ownership.test.ts` `activation generations are durable, monotonic and workspace-qualified…` | implemented |
| DATA-9 | THE extension MUST NOT write 0.1.5's records; it MUST read a workspace's `workspace-state.json` for its `facade.pins`, `windows/<hash>.json` for a 0.1.5 window's key, `ptyd/sockets/` for 0.1.5's supervisors, and `facade.workspaceKey` and `facade.orchestratorEmptyWorkspaceKey` for a window without a folder. | `extension/vscode/src/host/legacyPins.ts` `readLegacyPins`, `legacyStateFile`; `extension/vscode/src/host/implementation.ts` `legacyPredecessor`, `folderlessOwner`; `extension/vscode/src/host/framework/workspace.ts` `folderlessWindowKey`, `folderlessWindows`, `folderlessPinsForUri`; `extension/vscode/src/record/workspace.ts` `windowKey`; `extension/vscode/src/base/ptydRegistry.ts` `ptydRecords` | `extension/vscode/src/test/record.workspace.test.ts` `…a window whose extensions restart finds the key it claimed its runs under…`; `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `a fresh window imports the exact saved empty workspace before its URI ledger existed…` | implemented |
| DATA-10 | THE upgrade from 0.1.5 MUST keep `legacy-cutover.json`, version 1, with `runs`, `snapshots` and the optional `recoveries` and `unrecognizedPins`, MUST change it under `legacy-cutover.json.lock`, and MUST refuse a record of another shape. | `extension/vscode/src/host/legacyCutover.ts` `journal`, `readCutover`, `save`, `legacyPinMigration` | `extension/vscode/src/test/host.legacyCutover.test.ts` `freezes the saved Pins before it stops the workspace’s agents…`, `two workspace Pins for an exact legacy run share a durable recovery after exit…` | implemented |
| DATA-11 | THE Window Component MUST keep `handover.json` (`version` 1, `token`) and `terminals.json` (`version` 1, `epoch`, `retired`) in its log folder and `home.json` (`home`) in its global storage, MUST write each whole, and MUST remove `home.json` WHILE Facade Code: Home is unset. | `extension/vscode/src/record/windowIdentity.ts` `windowToken`; `extension/vscode/src/record/windowTerminals.ts` `beginWindowTerminals`, `claimRetiredTerminals`, `retireWindowTerminals`; `extension/vscode/src/host/home.ts` `homeRecordOf`, `rememberHome`, `rememberedHome`; `extension/vscode/src/host/window.ts` `activate` | `extension/vscode/src/test/record.windowIdentity.test.ts` `the continuing window retains its key across different editor sessions…`, `an unclaimed terminal handoff survives empty reloads and only the current epoch can consume it` | implemented |
| DATA-12 | IF the roster, the Pin restore round or the URI ledger cannot be read or has another shape, THEN THE extension MUST stop the window's start with words naming the file and MUST leave the file as it is; IF the carried Pins, a window record or `identity.json` cannot be read, THEN it MUST take nothing from it and leave it, logging the carried Pins once; IF a stored panel preference has a shape this build does not read, THEN it MUST ignore it and log one line. | `extension/vscode/src/host/framework/workspace.ts` `readRoster`, `readRound`, `FrameworkWorkspace.readLegacyRecovery`, `folderlessWindowKey`, `folderlessPinsForUri`; `extension/vscode/src/record/workspace.ts` `readUris`; `extension/vscode/src/host/framework/index.ts` `activateFramework`; `extension/vscode/src/ui/order.ts` `PanelPrefs` | `extension/vscode/src/test/record.workspace.test.ts` `valid JSON that is not a record cannot break activation`, `normalization follows the execution platform and a malformed ledger fails without changing identity`; `extension/vscode/src/test/host.frameworkWorkspace.test.ts` `an unrecognized legacy recovery file leaves ordinary Pins usable and preserves the file`; `extension/vscode/src/test/record.windowIdentity.test.ts` `a corrupt existing window record fails without inventing a different owner identity` | implemented |

### Invariants

- Every file is written whole by rename; no reader sees part of a write.
- Each file of the extension folder changes only under its lock, and a lock is never taken from a holder that runs.
- A workspace key, once bound, names one workspace URI for good.
- Facade Extension never writes Facade Framework's files or 0.1.5's records.
- A record that cannot be read is never rewritten.

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| The roster or a Pin's fields | `extension/vscode/src/host/framework/workspace.ts` `readRoster`, `SavedRoster`; `extension/vscode/src/core/ports.ts` `FrameworkPin`; `extension/vscode/src/host/pins.ts` `isPin` | `npm run compile`, `npm test` (`host.frameworkWorkspace.test.ts`, `host.frameworkAgentPins.test.ts`) | This file; [workspace agents](../workspace-agents.md) |
| The key, the ledger, `identity.json` | `extension/vscode/src/record/workspace.ts` | `npm test` (`record.workspace.test.ts`, `host.frameworkWorkspace.test.ts`) | This file |
| A workspace-state key | The owner's code in the table above | `npm test` (`model.test.ts`, `host.frameworkStart.test.ts`) | This file and the owner's rule |
| The Window Component's files | `extension/vscode/src/record/windowIdentity.ts`, `extension/vscode/src/record/windowTerminals.ts`, `extension/vscode/src/host/home.ts` | `npm test` (`record.windowIdentity.test.ts`, `host.activation.test.ts`) | This file; [window](../window.md) |
| 0.1.5's records, the upgrade's journal | `extension/vscode/src/host/legacyPins.ts`, `extension/vscode/src/host/legacyCutover.ts` | `npm test` (`host.legacyCutover.test.ts`, `host.legacyPinRecovery.test.ts`) | This file; [window](../window.md) |

Run the commands from `extension/vscode/`. A change to a stored format, key or file name is a contract change: it keeps a
reader of the earlier format and follows [the compatibility review](../../islands/engineering.md), with a test that
reads a file an earlier build wrote.

### Pitfalls

- The panel's keys are stored with a doubled prefix, `facade.orchestrator.facade.panel.…`: `PanelPrefs` names them
  `facade.panel.…` and `panelPreferences` adds `facade.orchestrator.`. A test that drives `PanelPrefs` directly sees
  the short names.
- Every versioned reader refuses another `version`: a newer build that raises one stops an older build's window, as a
  damaged file does (DATA-12).
- `withWorkspaceLock` turns a lock wait over 5 seconds into `another window is updating this workspace. Try again`,
  which reaches the person inside a Pin's or an Unpin's failure words.
- `PinRestoreRound` tells a live window by its process ID and start time; on a machine where the start time cannot
  be read, a process that reuses an ID can keep an old round.
- `identity.json` is written only when the key's folder is made; a folder that exists without it is read as a
  workspace with no proof of its URI.

### Inconsistencies and open questions

1. **A folder window that becomes a multi-root workspace starts a new roster.** Its URI changes to the workspace
   file's, and only a 0.1.5 window record could carry the folder's key across (`record/workspace.ts` `windowKey`);
   0.1.6 writes none. Its Pins stay with the folder, and reopening the folder finds them; the editor journey
   (`conversionDriver.ts`) pins the agent again in the new workspace. The earlier text and the comments of
   `record/workspace.ts` say the folder's key is kept. Options: keep; write a window record again.
2. **Nothing is ever removed.** A workspace's folder, roster and ledger binding, the claims and the upgrade's journal
   stay for good, also for a workspace that is gone. Effect: small files that only grow in number. Options: keep, as
   each is small; remove a workspace's folder with its ledger binding after a time without use.
3. **Records without a version.** `identity.json`, the Pin restore round and the claims have no `version`, so a
   change to their shape cannot be told from damage. Options: add one at the next change of each; keep.
4. **The panel's keys are doubled.** The card and project orders, filter and selection are stored as
   `facade.orchestrator.facade.panel.order`, `.projects`, `.filter` and `.selection` (Pitfalls). The person sees nothing of it; a
   reader of the workspace state must know the doubled prefix. Options: keep; store them as `facade.panel.*`, reading
   the doubled keys once.
5. **Rules without a test of their own:** the whole-file write and the file mode of DATA-1, the activation's removal
   of DATA-5, the tab places of DATA-7 and the `home.json` removal of DATA-11.
