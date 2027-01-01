# Extension storage

Use DATA for VS Code files, keys and upgrades. For the user action that saves a Pin see
[workspace agents](../vscode/workspace-agents.md). JetBrains uses [project preferences](../../islands/jetbrains.md).

Stored names and formats are published contracts. Keep a reader for earlier records when they change.
Every window that uses the Facade home reads and writes these files, each change under the lock of the file it
changes, so the windows of one workspace share one roster. VS Code's workspace state belongs to one window's workspace
in one editor profile. It keeps the panel's filter, card and folder orders, selection and the places of agent tabs.

## Rules

| ID | Rule |
| --- | --- |
| DATA-1 | THE extension MUST keep its files in `extension/` in the Facade home, MUST write each one whole to a new file in the same folder, flushed, then renamed over it, and MUST make a new file readable by its user alone on macOS and Linux. |
| DATA-2 | WHEN a window opens, THE extension MUST take the workspace's key from the URI ledger's binding of its workspace file's or first folder's URI, ELSE, for a window without a folder, from its workspace state, ELSE from the first 16 hexadecimal digits of the URI's SHA-256, hashed again with the key WHILE another URI owns it; WHEN it makes the key's folder, it MUST write `identity.json` with the URI; a window without a folder MUST save its key in its workspace state. |
| DATA-3 | WHEN a window with a folder or a workspace file opens, THE extension MUST bind its normalized URI (no trailing slash; lower case except on Linux) to its key in `workspace-uris.json` under its lock, MUST move a key to another URI only where that key's own window proved the move, MUST keep a key reserved for its URI, and IF the ledger changed since the key was resolved, THEN MUST fail; a window without a folder MUST NOT write the ledger. |
| DATA-4 | THE roster MUST be `workspaces/<key>/orchestrator-workspace.json`, version 1, with `members`, `pins`, `hidden`, `imported`, `importedPins` and an optional `legacyWorkspaceKey`; THE extension MUST read and write it under `orchestrator-workspace.json.lock`, and IF the lock is not free within 5 seconds, THEN fail with `another window is updating this workspace. Try again`. |
| DATA-5 | THE Pin restore round MUST be `workspaces/<key>/orchestrator-pin-restore.json` with `generation`, `activations` (`id`, `pid`, `start`) and, once done, `failures` (`id`, `reference`, `reason`); THE extension MUST change it under `orchestrator-pin-restore.json.lock`, MUST hold `orchestrator-pin-restore.lock` for a whole restoration, and WHEN a window closes, MUST remove its activation. |
| DATA-6 | THE carried Pins MUST be `workspaces/<key>/orchestrator-legacy-pins.json`, version 1, with `pending`, `attempts`, `unrecognized` and the optional `reports`, `commits`, `removed` and `restarts`; THE extension MUST change them under the roster's lock, MUST keep `unrecognized` as read, and WHEN the roster holds a carried Pin's conversion, MUST remove it from them. |
| DATA-7 | THE extension MUST keep in VS Code's workspace state, under the keys of this page's table, the card and project orders, filter and selection, each agent tab's place, and a window without a folder's key, and MUST remove a tab's place when its tab ends. |
| DATA-8 | WHEN an owner is claimed, THE extension MUST write `claims/<SHA-256 of the owner>.json` with the owner, the next generation and a new random token, under its lock, and MUST NOT lower a generation. |
| DATA-9 | THE extension MUST NOT write 0.1.5's records; it MUST read a workspace's `workspace-state.json` for its `facade.pins`, `windows/<hash>.json` for a 0.1.5 window's key, `ptyd/sockets/` for 0.1.5's supervisors, and `facade.workspaceKey` and `facade.orchestratorEmptyWorkspaceKey` for a window without a folder. |
| DATA-10 | THE upgrade from 0.1.5 MUST keep `legacy-cutover.json`, version 1, with `runs`, `snapshots` and the optional `recoveries` and `unrecognizedPins`, MUST change it under `legacy-cutover.json.lock`, and MUST refuse a record of another shape. |
| DATA-11 | THE Window Component MUST keep `handover.json` (`version` 1, `token`) and `terminals.json` (`version` 1, `epoch`, `retired`) in its log folder and `home.json` (`home`) in its global storage, MUST write each whole, and MUST remove `home.json` WHILE Facade Code: Home is unset. |
| DATA-12 | IF the roster, the Pin restore round or the URI ledger cannot be read or has another shape, THEN THE extension MUST stop the window's start with words naming the file and MUST leave the file as it is; IF the carried Pins, a window record or `identity.json` cannot be read, THEN it MUST take nothing from it and leave it, logging the carried Pins once; IF a stored panel preference has a shape this build does not read, THEN it MUST ignore it and log one line. |

## The extension folder

The default is `~/.facade/extension`. A home chosen with `FACADE_HOME` or the editor setting changes the root.
A newly allocated workspace key uses 16 hexadecimal digits (DATA-1, DATA-2).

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

## The roster

| Field | Holds |
| --- | --- |
| `version` | 1 |
| `members` | The workspace's agents (AGENT-2), each `{"machine_id", "agent_id"}` |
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
| `conversation.builtIn` | The built-in type 0.1.5 recorded for an added entry (AGENT-32) |
| `launch` | `{"args", "model", "effort"}` of a start in this window (AGENT-19) |
| `restartAttempt` | The request ID of a restart not yet confirmed, `start-<Unix time in milliseconds>-<32 hexadecimal digits>`; an earlier build's, `start-` and 32 hexadecimal digits, has no time (AGENT-26) |

```json
{"version":1,"members":[{"machine_id":"0f12abcd-…","agent_id":"a3"}],
 "pins":[{"id":"pin-5d1e…","machine_id":"0f12abcd-…","agent":"a3","location":"0f12abcd-…:/work/shop","cwd":"/work/shop",
 "name":"Ada","launch":{"args":[],"model":"gpt-5","effort":"high"},
 "conversation":{"environment":"machine:0f12abcd-…","cli":"codex","sessionId":"019a…"}}],
 "hidden":[],"imported":true,"importedPins":true}
```

## The Pin restore round

| Field | Holds |
| --- | --- |
| `generation` | The round's random ID |
| `activations` | Each window of the round: a random ID, its extension host's process ID and that process's start time |
| `failures` | Once the round is done: each failed Pin's ID, its agent's reference and the reason (AGENT-28) |

A window that opens keeps the round while one of its windows still runs, its process ID alive with the same start
time; otherwise it starts a round with a new `generation`. A window that joins a done round takes its `failures`.

## The carried Pins

| Field | Holds |
| --- | --- |
| `version` | 1 |
| `pending` | The 0.1.5 Pins that wait: as a Pin, without `machine_id` and `agent` |
| `attempts` | The IDs of pending Pins whose resume may be under way |
| `unrecognized` | 0.1.5's Pin entries this build cannot read, as they were |
| `reports` | Each pending Pin whose failure was reported, with its reason |
| `commits` | Each converted Pin's ID with its agent's reference, until the roster holds it |
| `removed` | The IDs of pending Pins unpinned while they waited |
| `restarts` | Each pending Pin without a saved session whose start may be under way, with its request ID (AGENT-26) |

## Workspace state

VS Code keeps these for the window's workspace in one editor profile; two profiles open on one workspace keep two.

| Key | Holds | Rule |
| --- | --- | --- |
| `facade.orchestrator.facade.panel.projects` | Manual order of projects as an array of machine and normalized main-folder keys. Absent until first moved. Later projects append and absent projects keep their slots. Earlier builds ignore this optional key. | VIEW-42 |
| `facade.orchestrator.facade.panel.order` | The cards' order, as `<machine ID>/<agent number>` keys | VIEW-42 |
| `facade.orchestrator.facade.panel.filter` | The filter: none until the person chooses one, for PICK-12's default, Auto with a workspace folder and All without; `{"kind":"auto"}` for Auto; `{"kind":"agents","choices":[]}` for All; the checked locations as `{"kind":"directory","machineId","folder","label"}`; an earlier build's choices, read | PICK-12 |
| `facade.orchestrator.facade.panel.selection` | The selected card's key | VIEW-43 |
| `facade.launch.cli` | An earlier build's last CLI. No longer read or written | PICK-23 |
| `facade.launch.start` | Left by earlier builds: the last accepted start's machine and folder. Nothing reads or writes it now | PICK-23 |
| `facade.orchestrator.launchLocations.<machine ID>` | An earlier build's list of folders. No longer read or written | PICK-23 |
| `facade.tabPlaces` | Each running agent's tab place, by key: `{"column": n}` or `"hidden"`; a key leaves with its tab | TAB-36 |
| `facade.reloadedForUpdate` | The version for which the window last asked to reload, so that it asks once per version | WIN-38 |
| `facade.orchestratorEmptyWorkspaceKey` | A window without a folder's key; 0.1.5 wrote it too | DATA-2 |
| `facade.workspaceKey` | 0.1.5's workspace key, read for a window without a folder | DATA-9 |

The panel's keys carry the `facade.orchestrator.` prefix that `activateFramework` adds to the panel's own names
(`facade.panel.order` and the others).

## The Window Component's files

WIN-32 covers window identity, WIN-34 covers stale tabs and WIN-9 sets the Facade home for a remote window.

| File | Where | Holds | Kept |
| --- | --- | --- | --- |
| `handover.json` | The Window Component's log folder for the window | `{"version":1,"token"}`: the window's identity across reloads | As long as VS Code keeps that folder |
| `terminals.json` | The same folder | `{"version":1,"epoch","retired"}`: the agent tabs earlier activations left, by their owner's claim | The same |
| `home.json` | The Window Component's global storage on this computer | `{"home"}`: the Facade home this computer's local windows use | Removed when Facade Code: Home is unset |

## 0.1.5's records

| Record | Read for | By |
| --- | --- | --- |
| `workspaces/<key>/workspace-state.json`, its `facade.pins` | The workspace's Pins, carried into the roster | WIN-25, AGENT-31 |
| `windows/<hash>.json`: `key`, `folders`, `at`, `uri` | The 0.1.5 key of a window whose URI changed, or that has no folder, by the window's token | DATA-2, WIN-23 |
| `ptyd/sockets/*.json`; the supervisor sockets in `/tmp/facade-ptyd-<uid>/` on macOS and Linux | The 0.1.5 agents of the workspace, to stop and resume them | WIN-24 |
| VS Code's `facade.workspaceKey`, `facade.orchestratorEmptyWorkspaceKey` | A window without a folder's 0.1.5 key | DATA-2 |

## Why it works this way

- Files in the Facade home, not VS Code's workspace state: windows of one workspace in two profiles, or a remote
  window and its local Window Component, share nothing in VS Code, while every window that uses the Facade home reaches
  its files.
- One lock per file, held only for a read and a write, so that two windows never lose each other's change. The lock
  is never taken from a holder that runs, as a slow disk must not let two writers in.
- A whole-file write by rename, so that a reader in another window never sees half a roster.
- A key bound in a ledger rather than a hash alone, so that a key is never taken by another URI, and a URI keeps its
  key whatever window opens it.
- A record that cannot be read stops what needs it and is never rewritten: a guess would lose the person's Pins.

## Before changing a stored field

Never delete a workspace folder, roster or ledger binding, even when the workspace is gone.

Exercise the reader with a file an earlier build wrote. Follow the
[compatibility review](../../../framework/engineering.md#compatibility-contracts).

## Pitfalls

- A malformed `workspace-uris.json` exposes a gap in DATA-12. Startup stops and leaves the file
  untouched, but the error and the notification omit the filename. The log says
  `Invalid workspace URI ownership record.` The notification refers to invalid saved workspace
  information (WIN-15).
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

## Inconsistencies and open questions

1. **A folder window that becomes a multi-root workspace starts a new roster.** Its URI changes to the workspace
   file's, and only a 0.1.5 window record could carry the folder key across. Version 0.1.6
   writes none. The Pins remain with the original folder and reappear when it reopens. The
   conversion test pins the agent again in the new workspace. Older guidance and source comments
   say the key survives. Whether to restore the window record remains open.
2. **Nothing is ever removed.** A workspace's folder, roster and ledger binding, the claims and the upgrade's journal
   stay for good, also for a workspace that is gone. Effect: small files that only grow in number. Options: keep, as
   each is small; remove a workspace's folder with its ledger binding after a time without use.
3. **Records without a version.** `identity.json`, the Pin restore round and the claims have no `version`, so a
   change to their shape cannot be told from damage. Options: add one at the next change of each; keep.
4. **The panel's keys are doubled.** The card and project orders, filter and selection are stored as
   `facade.orchestrator.facade.panel.order`, `.projects`, `.filter` and `.selection` (Pitfalls). The person sees nothing of it; a
   reader of the workspace state must know the doubled prefix. Options: keep; store them as `facade.panel.*`, reading
   the doubled keys once.
