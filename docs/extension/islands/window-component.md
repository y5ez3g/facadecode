# Window Component

## Guide

The Local Window Component island is the code of the Window Component, `facade.facadecode-window`, and the workspace
extension's side of talking to it. VS Code runs Facade Extension where the workspace is, which in a remote window is
the remote machine. Only a UI extension runs where the window is and sees what belongs to the window itself: its log
folder, its terminal objects across a restart of the workspace's extension host, and its remote authority. The
component gives the window an identity and closes the agent tabs an earlier extension host left behind. It also
decides a window's Facade home, for both components (`host/home.ts`). Facade Extension works without the component
([WIN-33](../spec/window.md)).

Its two parts:

- **Window identity**: `extension/vscode/src/base/windowIdentity.ts`, `extension/vscode/src/host/home.ts`,
  `extension/vscode/src/host/window.ts`, `extension/vscode/src/host/windowComponent.ts`, `extension/vscode/src/record/ownership.ts`,
  `extension/vscode/src/record/windowIdentity.ts`.
- **Stale tab cleanup**: `extension/vscode/src/host/windowTerminals.ts`, `extension/vscode/src/record/windowTerminals.ts`.

The component's package is `extension/vscode/window/package.json`; its entry point, `extension/vscode/src/host/window.ts`, is bundled
alone as `dist/window.js`. What it does for a window is in [window](../spec/window.md): the Facade home
([WIN-4](../spec/window.md) to [WIN-9](../spec/window.md)), the identity ([WIN-31](../spec/window.md) to
[WIN-33](../spec/window.md)) and stale tabs ([WIN-34](../spec/window.md), [WIN-35](../spec/window.md)).

```mermaid
flowchart LR
    subgraph W["Workspace extension host: this machine or a remote one"]
        R["root: useFacadeHome"]
        M["Legacy migration: legacyPredecessor"]
        T["Editor tabs: AgentTerminals"]
        P["Roster and Pins: legacyWindowInstance"]
    end
    subgraph U["UI extension host: this computer"]
        C["Window Component: window.ts"]
        WT["WindowTerminals"]
    end
    M -->|"facade.window.identity"| C
    T -->|"facade.window.terminalOwner, facade.window.terminals"| C
    P -->|"facade.window.legacyInstance"| C
    C --> WT
    C -.->|"handover.json, terminals.json"| LF[("its log folder")]
    C -.->|"home.json"| GS[("its global storage")]
```

### What it owns

- The window's identity: the token in `handover.json` in the component's log folder (`windowToken`).
- `home.json` in the component's global storage: the Facade home this computer's local windows use, which a remote
  window's component reads (`rememberHome`, `useRememberedHome`).
- The deciding of a window's Facade home and its reload offer (`useFacadeHome`), which the workspace extension's root
  calls too.
- The registry of agent tabs (`WindowTerminals`): each owner's claim, the terminal object of each agent tab it
  registered, the capture of a tab being opened, and `terminals.json`, the titles an earlier host registered.
- The numbered claims of activations, in `claims/` in the extension folder (`nextOwnerClaim`).
- The four command names and the shapes of their requests and replies (`base/windowIdentity.ts`).

### Boundaries

It never does these:

- Start, stop or talk to an agent, or connect to Facade Framework.
- Make up an identity where its record is damaged or unreadable.
- Close a terminal it cannot tie to an earlier host's agent that came back: a person's own terminal, a tab with a
  live process, a group of tabs whose count does not match.
- Answer a caller of another editor session.
- Contribute a command, view or setting: its commands are registered at run time and called by the workspace
  extension alone.

### Who it talks to

| Who | How | Defined in |
| --- | --- | --- |
| VS Code, in the UI extension host | `context.logUri`, `context.globalStorageUri`, `vscode.window.terminals` and their open and close events, `vscode.env.sessionId`, `vscode.env.remoteName` | [VS Code's API](https://code.visualstudio.com/api/references/vscode-api) |
| Legacy migration | `facade.window.identity` (`WINDOW_IDENTITY_COMMAND`, `isWindowIdentity`); `nextOwnerClaim` | [migration](migration.md) |
| Editor tabs | `facade.window.terminalOwner` through `optionalTerminalOwner`; `facade.window.terminals` with `TerminalRegistration` | [TAB-36](../spec/terminals.md) |
| Roster and Pins | `facade.window.legacyInstance` through `legacyWindowInstance` | [DATA-9](../spec/interfaces/storage.md) |
| The root | `useFacadeHome`, `UnusableHome`, `unusableHomeText`, `homeReloadText`, `optionalTerminalOwner` | [window](../spec/window.md) |

Commands between the two components cross extension hosts as plain JSON. Requests use the same object shape on the
same host and across hosts. The receiving component checks each object's shape before using it
(`isTerminalRegistration`, `isWindowIdentity`).

### How it works

| File | What it does |
| --- | --- |
| `host/window.ts` | The component's `activate`: registers the four commands, each checking the session; `useWindowHome`. |
| `base/windowIdentity.ts` | The command names, request and reply types and their checks; `TERMINAL_REGISTRATION_MS`, 10 seconds. |
| `record/windowIdentity.ts` | `windowToken`: reads or makes `handover.json`; `DamagedWindowRecord`. |
| `host/home.ts` | `useFacadeHome`, `homePathOf`, `homeSetting`; `rememberHome`, `rememberedHome`, `useRememberedHome`; the reload offer. |
| `host/windowComponent.ts` | The workspace side: `optionalTerminalOwner`, `legacyWindowInstance`. Each asks the component once and waits for nothing; a missing component is none. |
| `record/ownership.ts` | `nextOwnerClaim`: numbered claims under a file lock. |
| `host/windowTerminals.ts` | `WindowTerminals`: the registry, its capture tickets, `retire`, `releaseHidden`. |
| `record/windowTerminals.ts` | `beginWindowTerminals`, `claimRetiredTerminals`, `retireWindowTerminals`: `terminals.json` under a file lock. |

**The identity.** The first command that needs it reads `handover.json`, or makes a random UUID there where the file
is missing. `facade.window.identity` answers it with the session, a remote window's authority (from its first folder
or its workspace file) and the component's version. A record that holds no valid token answers `damaged`, and one
that cannot be read answers `unreadable`, with the reason. The first `facade.window.identity` also runs
`useWindowHome`: a local window writes `home.json` and keeps it current as `facade.home` changes; a remote window
reads it and watches it. A local window whose `facade.home` is unusable answers no identity.

**The window's claim.** As the workspace extension activates, `optionalTerminalOwner` asks `facade.window.terminalOwner`
for the token, takes the next claim for the owner `framework-terminal:<token>` with `nextOwnerClaim`, and registers it
with `facade.window.terminals` `activate`, `handedOver`. A claim's generation only goes up, under the claim file's
lock, so an earlier activation, whose generation is lower, can never take back its successor's tabs.

**Registering a tab.** For each agent tab, the workspace host asks for a ticket (`begin`), creates the terminal, and
confirms it (`finish`) once its own host has seen the terminal open. The component, which saw the open event in its
host, ties that run to the one terminal opened meanwhile; with none or more than one, it ties nothing. A ticket lasts
10 seconds. Where the component has started again while the workspace host went on, `begin` is refused, and the
workspace host registers its claim again first.

**Retiring stale tabs.** When the component's host stops, `WindowTerminals.dispose` writes each owner's registered
runs and tab titles to `terminals.json`; the next start reads them once (`beginWindowTerminals`) and keeps the
terminals open at that moment as candidates. When the workspace host's pinned tabs are open, it sends `retire` with
every run it brought back and those it keeps hidden (`retirePredecessor`). For each title of the earlier owner, the
component disposes of the candidate tabs with that title only where every run of that title came back, each tab's
creation options hold a name and nothing else, as an earlier host's agent tab's do, it has no live process, and their
number equals the runs'. A run brought back
hidden also loses the terminal still registered for it (`releaseHidden`). `retire` acts once per activation.

## Reference

### Interface

| File | Name | Granted to |
| --- | --- | --- |
| `host/home.ts` | `useFacadeHome`, `UnusableHome`, `unusableHomeText`, `homeReloadText` | Root |
| `host/windowComponent.ts` | `optionalTerminalOwner` | Root |
| `host/windowComponent.ts` | `legacyWindowInstance` | Roster and Pins |
| `base/windowIdentity.ts` | `WINDOW_IDENTITY_COMMAND`, `WindowIdentity`, `isWindowIdentity` | Legacy migration |
| `base/windowIdentity.ts` | `WINDOW_TERMINALS_COMMAND`, `TerminalOwner`, `TerminalRegistration`, `TERMINAL_REGISTRATION_MS` | Editor tabs |
| `base/windowIdentity.ts` | `isTerminalRegistration`, `isWindowToken`, `TERMINAL_REGISTRATION_MS` | Stale tab cleanup |
| `host/windowTerminals.ts` | `WindowTerminals` | Window identity |
| `record/ownership.ts` | `nextOwnerClaim` | Legacy migration |
| `host/window.ts` | `activate` | The component's entry point |

The commands:

| Command | Request | Reply |
| --- | --- | --- |
| `facade.window.identity` | The session | `{version: 1, session, token, remote?, component?}`; `{version: 1, session, damaged: true}`; `{version: 1, session, unreadable}`; nothing for another session or an unusable local home |
| `facade.window.terminalOwner` | The session | `{version: 1, session, token}` |
| `facade.window.legacyInstance` | The session | `{version: 1, session, token, instanceId}`, `instanceId` `win-` and 16 hex digits, only where the identity record existed before this start |
| `facade.window.terminals` | `{session, claim, kind}`: `activate` with `handedOver`; `begin` with `run`; `finish` or `cancel` with `run` and `ticket`; `retire` with `runs` and `hidden` | `true` or `false`; a ticket for `begin` |

The files:

| File | Where | Holds |
| --- | --- | --- |
| `handover.json` | The component's log folder for the window | `{version: 1, token}` |
| `terminals.json` | The same folder | `{version: 1, epoch, retired: [{claim, runs: [{run, title}]}]}` |
| `home.json` | The component's global storage on this computer | `{home}` |
| `claims/<sha-256 of the owner>.json` | The extension folder of the Facade home | `{owner, generation, token}` |

### Invariants

- No identity is made up: a damaged or unreadable record is reported as such.
- Every command answers only the current editor session.
- A claim's generation only goes up; an older claim's requests are refused.
- A tab is closed only where every run of its title came back, it has no live process and the count matches exactly;
  `retire` acts once per activation.
- `terminals.json` and the claim files are written whole, under their file locks.

### Change guide

- **Files.** The table in [How it works](#how-it-works); the package is `extension/vscode/window/package.json`, and
  `extension/vscode/scripts/build.mjs` checks that the two components name each other in their extension packs and share
  one version.
- **Behavior.** [window](../spec/window.md), [WIN-4](../spec/window.md) to [WIN-9](../spec/window.md) and
  [WIN-31](../spec/window.md) to [WIN-35](../spec/window.md); the pinned-tab procedure that ends in `retire` is
  [TAB-36](../spec/terminals.md).
- **Tests.** `npm test` from `extension/vscode/`: `windowTerminals.test.ts`, `host.windowComponent.test.ts`,
  `record.windowIdentity.test.ts`, `ownership.test.ts`, `host.activation.test.ts`; `npm run test:package` for the
  packaged component.
- **Compatibility.** The commands cross extension hosts and versions, since a remote window's workspace extension
  and its local component update apart: a new field is optional, and a request of an unknown shape is refused.

Read the code in this order:

1. `host/window.ts`: `activate`.
2. `record/windowIdentity.ts`: `windowToken`.
3. `host/windowComponent.ts`: `optionalTerminalOwner`; `record/ownership.ts`: `nextOwnerClaim`.
4. `host/windowTerminals.ts`: `WindowTerminals.request`, `WindowTerminals.retire`.

### Pitfalls

- The `component` version in the identity reply is read by nothing yet. It stays: the two components are installed and
  updated apart, and the reply is their interface.
- `home.json` is written or read only once `facade.window.identity` has been asked in that window; that ask is the
  upgrade's, in `legacyPredecessor`.
- The registry's candidates are the terminals open when the component started, not later ones: a tab opened after
  its start is never retired.
- A terminal's displayed title can carry a spinner frame; titles are compared with the frame removed (`unspun`).
- An old terminal that never reports its process ID within 10 seconds keeps its own title group from being retired,
  and no other.
