# Architecture

## Guide

Facade Extension is the editor's entry point to Facade Framework: it shows the agents Facade Framework runs, starts and
stops them, and opens their terminals in VS Code. It runs no CLI itself ([EXT-1](../spec/overview.md)). This page is the map of where its code
runs, the islands of `extension/vscode/src` and the rules between them, and the order of the operations that cross islands.
Each island has its own page in this folder. The words are those of the extension's [glossary](../glossary.md) and of
Facade Framework's [glossary](../../framework/glossary.md); Facade Framework's own map is its
[architecture](../../framework/islands/architecture.md).

### JetBrains

The [Kotlin client](../../../extension/jetbrain/) runs in the IDE process and uses the same Daemon API. It has ten
islands of its own, one for each package. [Its island page](jetbrains.md) says what each one owns and how they work
together, and its [island file](../../../extension/jetbrain/islands.json) names every use between them (JB-21). The rest
of this page is about VS Code.

### Processes

```mermaid
flowchart LR
    subgraph PC["The person's computer"]
        UI["local UI extension host<br/>Window Component"]
        R["editor window<br/>tabs, panel, pickers"]
        P["the panel's page<br/>a webview"]
    end
    subgraph M["The workspace's machine: this computer, or the remote host"]
        W["workspace extension host<br/>Facade Extension"]
        D["Facade Framework<br/>keeper and daemon"]
        C["CLIs, the keeper's children"]
    end
    W <-->|four window commands| UI
    W <-->|state, then the person's actions| P
    W -->|VS Code API: tabs, Quick Picks, notifications| R
    W -->|Daemon API v1| D
    D --> C
```

A window of Facade Extension has three parts of its own, each in its own process, and uses Facade Framework, which is
no part of the editor:

| Process | Program | Where it runs | Lives | Holds |
| --- | --- | --- | --- | --- |
| Workspace extension host | The workspace extension `facade.facadecode`, `dist/extension.js` | Where the window's workspace is: this computer in a local window, the remote host in a Remote-SSH, WSL or Dev Containers window | From the window's start until it closes or reloads | The connection to Facade Framework, the roster, the panel's model and commands, the pickers, and each agent tab's terminal |
| Local UI extension host | The Window Component `facade.facadecode-window`, `dist/window.js` | Always this computer | As long as the window | The window's identity and its agent tabs' terminal objects |
| The panel's page | `dist/webview/webview.js` in a webview | The editor's renderer | While the panel shows; each new showing loads a new page | What the host last sent it: the cards, their details, the scroll position |
| Facade Framework | `facade keeper` and `facade daemon` of the Facade home | The workspace's machine | Apart from any window ([LIFE-37](../../framework/spec/lifecycle.md) to LIFE-40) | The agents, their terminals and their messages |

**Starting.** VS Code activates the workspace extension once the window has started. Unless an update by Restart
Extensions makes it reload the window ([WIN-38](../spec/window.md)), it finds the window's Facade home
([WIN-4](../spec/window.md)), runs the program it carries as `bin/facade daemon --takeover` ([WIN-2](../spec/window.md)), and connects
through the home's launcher, `framework/bin/facade` ([WIN-3](../spec/window.md)). What `--takeover` does is Facade
Framework's [install and upgrade](../../framework/spec/network.md#install-and-upgrade). The workspace extension
declares the bundled release in its `facadeFrameworkVersion` field ([DEV-9](engineering.md)). The connection is Facade
Framework's [Daemon API](../../framework/spec/interfaces/daemon-api.md) v1 on the home's socket or pipe
([DAPI-1](../../framework/spec/interfaces/daemon-api.md)); the operations the extension uses are listed by
[CALL-5](../spec/interfaces/framework.md). Only the workspace extension host connects: the Window Component and the page never do.

**Agents live in Facade Framework.** Its keeper runs every CLI
([KAPI-4](../../framework/spec/interfaces/keeper-api.md)), apart from any window
([LIFE-37](../../framework/spec/lifecycle.md)), so the extension can select which agents to stop when a window closes or reloads ([WIN-21](../spec/window.md)). An agent tab is a view of an agent's terminal, an Attach ([TAB-20](../spec/terminals.md)).

**A remote window.** The workspace extension runs on the remote host and uses the Facade Framework of that host's Facade
home; the Window Component stays on this computer ([EXT-6](../spec/overview.md)).

**The Window Component.** Only an extension of the UI host runs where the window is. The Window Component gives the
window an identity that outlives a reload, and holds the terminal objects of the window's agent tabs, so that a new
extension host can close the tabs an earlier one left ([WIN-31](../spec/window.md), [WIN-34](../spec/window.md)). It answers four commands that no menu or palette
shows ([CMD-15](../spec/interfaces/commands.md)). The workspace extension installs it with its extension pack ([DEV-11](engineering.md)); without it, the window works and
leaves stale tabs open.

**The page.** The panel's page draws what the host sends it and tells the host what the person did; the host decides
everything else, from the cards' order to the words on them ([VIEW-58](../spec/panel.md)).

### Islands

An island owns its data and offers a few interfaces; here an island is a group of files. `extension/vscode/islands.json` names
the owner of every production file and, for each file that others use, the names it offers each of them. Six medium
islands hold fifteen small ones. Three owners sit beside them: the root, which composes the islands; the migration
adapter, which upgrades a workspace from 0.1.5; and the shared contracts.

```text
extension/vscode/src
├── root                          activation and disposal; it gives each island what it needs
├── migration adapter             the upgrade from 0.1.5: read-only queries of its supervisor, the cutover journal
├── shared contracts              plain values and small functions that several islands use
├── Facade Framework connection
│   ├── Connection and reconnect          starting Facade Framework, the connection, deadlines, reconnects
│   └── Typed queries and subscriptions   the Daemon API's types, calls and watches
├── Workspace agents
│   ├── Roster and Pins           the workspace's saved agents and Pins, in the extension folder
│   ├── Agent operations          start, stop, resume and rename; the agents watch; what a card knows of its agent
│   └── Pin recovery              Pin restoration, and the Pins kept from 0.1.5
├── Terminal view
│   ├── Editor tabs               the agent tabs: where they open, their pin marks, their order after a reload
│   └── Terminal data and input   what a tab draws, the keys and mouse it sends, its colors
├── Launch and locations
│   ├── Directory catalog                 the locations Facade Framework reports
│   ├── Location rows             a location's row in a picker
│   └── New Agent flow            New Agent up to the start; the terminals' environment; Install 'facade' Command in PATH
├── Panel and pickers
│   ├── Card model and filtering  the cards, their order, the filter
│   ├── Webview                   the panel's view, its page and the panel's commands
│   └── Agent pickers             Resume Agent, Go to Agent, Manage Machines, Rename and Stop; the settings commands; notifications
└── Local Window Component
    ├── Window identity           the window's identity; the Facade home setting, and its record for a remote window
    └── Stale tab cleanup         closing the tabs an earlier extension host left
```

Each medium island and the migration adapter have a page here: [Facade Framework connection](framework-connection.md),
[Workspace agents](workspace-agents.md), [Terminal view](terminal-view.md),
[Launch and locations](launch-and-locations.md), [Panel and pickers](panel-and-pickers.md),
[Local Window Component](window-component.md) and the [migration adapter](migration.md). The root and the shared
contracts are described on this page.

### Rules

#### The island map

1. **ISL-1** Every production file, each `.ts` file under `extension/vscode/src` outside `test/`, has exactly one owner in
   `extension/vscode/islands.json`: the root, the migration adapter, the shared contracts or one small island. A file the map
   names that does not exist fails the check.
2. **ISL-2** A file uses another owner's file only through the names that file offers its owner in the map's
   `interfaces`. A wildcard import or a whole module from another owner is private. A name offered and used by nobody
   fails the check, so the map holds exactly the interfaces in use.
3. **ISL-3** Two medium islands never depend on each other both ways.
4. **ISL-4** The checks read the source's syntax tree: a type-only import, a re-export, an `import()` type, `require`
   and a dynamic `import()` each count, with the names they take. A module named by a computed expression fails the
   check, as nobody could tell what it reaches.
5. **ISL-5** Every production file is reached from one of three entry points: `extension.ts`, the workspace extension;
   `host/window.ts`, the Window Component; `webview/panel.ts`, the page. No folder of 0.1.5's execution engine
   (`ptyd/`, `transport/`, `clis/`, `schema/`, `contract/`) exists.
6. **ISL-6** The 0.1.5 supervisor's client (`host/migration/`) and the cutover (`host/legacyCutover.ts`) are reached from
   the workspace extension's entry point alone: the Window Component's and the page's never reach them.

#### Layers

The folders of `extension/vscode/src` are layers. Each depends only on the layers below it, so the rules that decide what the
person sees never depend on the editor or on a socket.

| Layer | Holds | May import |
| --- | --- | --- |
| `extension.ts` | Activation | `host` |
| `host` | The editor's and the system's effects: the connection, terminals, files, notifications | `ui`, `core`, `record`, `base` |
| `ui` | The panel's model, the pickers, the commands | `core`, `webview/protocol.ts`, `base` |
| `core` | Plain contracts and names | `base` |
| `record` | The files of the extension folder | `base` |
| `webview` | The page | Nothing outside it |
| `base` | Small functions and types | Nothing |

7. **ISL-7** Every production file is in one of these layers, and its imports point only to its own layer or a layer
   the table lets it import.
8. **ISL-8** Only `extension.ts`, `host` and `ui` import `vscode`.
9. **ISL-9** Of the page's code, other layers import only `webview/protocol.ts`: the plain types the host and the page
   share, and the one function with which both say how long ago something was. The page's files import no package: the page's bundle holds nothing but its own code.
10. **ISL-10** No production file is part of an import cycle, type-only imports included.
11. **ISL-11** The terminal view, `host/terminal/`, imports nothing of `ui` but `ui/presentation.ts`: a tab calls no
    picker and no command flow.

#### Processes

12. **ISL-12** The workspace extension declares the extension kind `workspace` and runs in the window's workspace
    extension host. It alone connects to Facade Framework: the Facade Framework of its machine's Facade home ([WIN-4](../spec/window.md),
    [WIN-10](../spec/window.md)).
13. **ISL-13** The Window Component declares the extension kind `ui`, `api: none` and no contributions, carries no
    native program, and answers only `facade.window.identity`, `facade.window.terminalOwner`,
    `facade.window.legacyInstance` and `facade.window.terminals`, each only for the editor session that asks.
14. **ISL-14** The build makes three bundles, one for each entry point: `dist/extension.js` and `dist/window.js` for
    Node, and `dist/webview/webview.js` for the browser, the only file of `dist/webview/`. Each holds everything it runs
    but `vscode`.
15. **ISL-15** No bundle holds an execution engine: no module of 0.1.5's engine and no `node-pty`. Agents run in
    Facade Framework ([KAPI-4](../../framework/spec/interfaces/keeper-api.md)), never in an extension host.

#### Operations that span islands

The root calls the islands in a fixed order, so that each finds what it needs ready and a failure stops before anything
depends on it.

16. **ISL-16** Activation runs in this order, each step after the one before has succeeded:
    1. where the window still holds an earlier version's settings, the root reloads it once and starts nothing
       ([WIN-38](../spec/window.md));
    2. the root finds the window's Facade home ([WIN-4](../spec/window.md));
    3. the migration adapter reads whether this window continues a 0.1.5 workspace, asking the Window Component for the
       window's identity;
    4. the connection starts Facade Framework and connects ([WIN-2](../spec/window.md), [WIN-11](../spec/window.md));
    5. the migration adapter stops this workspace's 0.1.5 agents ([WIN-26](../spec/window.md));
    6. Roster and Pins opens the workspace's roster;
    7. the terminal view starts, holding the Window Component's terminal owner where the component answers ([WIN-35](../spec/window.md));
    8. Launch and locations starts reading the locations, the root watches the machines, Agent operations starts the
       agents watch, Panel and pickers registers the panel and its commands, and Launch and locations sets the
       terminals' environment and Install 'facade' Command in PATH;
    9. last, the root sets the context key `facade.implementation` to `framework`, which brings every other command to
       the Command Palette ([CMD-6](../spec/interfaces/commands.md)).
17. **ISL-17** Once the agents watch has loaded the workspace's agents, Agent operations restores the workspace's Pins
    ([AGENT-23](../spec/workspace-agents.md)), then the migration adapter resumes the 0.1.5 agents it stopped ([WIN-28](../spec/window.md)), and then, once the pinned agents'
    tabs have opened, the terminal view retires the tabs an earlier extension host left ([WIN-34](../spec/window.md), [TAB-36](../spec/terminals.md)).
18. **ISL-18** When a step of activation fails, the root disposes every part already made, in reverse order, and logs
    the step that failed; the window then says why, as [WIN-15](../spec/window.md) has it.
19. **ISL-19** When the window closes or reloads, the root waits for any Pin restoration within the host's shutdown
    allowance. If time remains, it applies the window's configured stop selection and waits for its receipt within that
    allowance. It then disposes every part in reverse order ([WIN-21](../spec/window.md)).
20. **ISL-20** Every file the extension writes has one owning island: Roster and Pins writes a workspace's roster, its
    Pin recovery record, its Pin restoration round, the URI ledger and the window records; the migration adapter the
    cutover journal; and the Local Window Component the window's token, the remembered Facade home, the owner claims
    and the record of retired terminals. A missing `facade.json` is Facade Framework's to write
    ([CMD-12](../spec/interfaces/commands.md)). [DATA-1](../spec/interfaces/storage.md) to
    [DATA-12](../spec/interfaces/storage.md) say what each holds.

Across islands an agent is always named by its full reference, its machine ID and agent number, never by a short
number, a row's place or a name ([CALL-7](../spec/interfaces/framework.md), [ARCH-8](../../framework/islands/architecture.md)). The panel asks Workspace
agents or Launch and locations for every effect; Launch and locations hands Agent operations a complete start; a tab's
close changes only the view, never the roster or the agent ([TAB-1](../spec/terminals.md)).

### Why it works this way

- **A Window Component apart from the workspace extension.** In a remote window the workspace extension runs on the
  remote host, where it cannot see the window's own session, its log folder or the terminal objects of its tabs. A UI
  extension sees them, so the window's identity and its stale tabs are the component's.
- **No CLI in the editor.** Facade Framework runs every CLI ([KAPI-4](../../framework/spec/interfaces/keeper-api.md)),
  so the editor's extension host can reload, crash or update without ending an agent, and Shell, VS Code and other
  agents see the same agents.
- **A page that only draws.** The host holds one model and decides every card from it; a page shown again starts from
  the host's state and can never disagree with it.
- **Rules a test checks.** The island map and the layers are checked by `npm test` on every pull request, so a private
  import or a cycle fails before review, as the Framework's crates enforce theirs through Rust's visibility.

### Not done

- The extension has no execution engine of its own: no PTY backend, no supervisor, no CLI wiring. It reads the 0.1.5
  supervisor only to upgrade a workspace from it ([WIN-22](../spec/window.md)).
- The page applies no rule and imports no package.
- The Window Component offers no API to other extensions, contributes nothing and starts no agent.
- Medium islands do not call each other both ways; the root wires them.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ISL-1 | THE map MUST name exactly one owner for every `.ts` file under `extension/vscode/src` outside `test/`: the root, the migration adapter, the shared contracts or one small island; IF the map names a file that does not exist, THEN the check MUST fail. | `extension/vscode/islands.json`; `extension/vscode/src/test/islands.test.ts` `violations` | `extension/vscode/src/test/islands.test.ts` `each production file has one owner and imports only public names granted to it` | implemented |
| ISL-2 | WHEN a file imports from a file of another owner, THE import MUST take only names that the map's `interfaces` entry of the target file offers the importer's owner, MUST NOT be a wildcard or whole-module import, AND every offered name MUST be used by its owner. | `extension/vscode/islands.json` `interfaces`; `extension/vscode/src/test/islands.test.ts` `violations` | `extension/vscode/src/test/islands.test.ts` `each production file has one owner and imports only public names granted to it`, `a foreign island cannot import a private name, wildcard or undeclared interface` | implemented |
| ISL-3 | THE medium islands MUST NOT depend on each other in both directions. | `extension/vscode/src/test/islands.test.ts` (the medium islands' edges); `extension/vscode/src/test/sourceGraph.ts` `sourceCycles` | `extension/vscode/src/test/islands.test.ts` `each production file has one owner and imports only public names granted to it` | implemented |
| ISL-4 | WHEN the checks build the source graph, THEY MUST count type-only imports, re-exports, `import()` types, `require` and dynamic `import()` with the names they take; IF a module specifier is computed, THEN the check MUST fail. | `extension/vscode/src/test/sourceGraph.ts` `dependenciesOf`, `productionGraph` | `extension/vscode/src/test/islands.test.ts` `AST dependencies retain exported names for type imports and re-exports` | implemented |
| ISL-5 | EVERY production file MUST be reachable from `extension.ts`, `host/window.ts` or `webview/panel.ts`, AND a production file MUST NOT lie in a folder `ptyd/`, `transport/`, `clis/`, `schema/` or `contract/`. | `extension/vscode/src/test/islands.test.ts` `reachable` | `extension/vscode/src/test/islands.test.ts` `only the workspace host reaches the migration adapter and every production source has an entry point` | implemented |
| ISL-6 | THE files under `host/migration/` and `host/legacyCutover.ts` MUST be reachable from `extension.ts` AND MUST NOT be reachable from `host/window.ts` or `webview/panel.ts`. | `extension/vscode/src/test/islands.test.ts` `reachable` | `extension/vscode/src/test/islands.test.ts` `only the workspace host reaches the migration adapter and every production source has an entry point` | implemented |
| ISL-7 | EVERY production file MUST belong to a layer (`extension.ts`, `host`, `ui`, `webview`, `core`, `record`, `base`) AND MUST import only its own layer or the layers `MAY_IMPORT` lists for it. | `extension/vscode/src/test/layers.test.ts` `MAY_IMPORT`, `layerOf` | `extension/vscode/src/test/layers.test.ts` `imports point down the layers only, and vscode is imported by the host, the UI and the activation alone` | implemented |
| ISL-8 | THE module `vscode` MUST be imported only by `extension.ts` and by files of `host` and `ui`. | `extension/vscode/src/test/layers.test.ts` `MAY_IMPORT_VSCODE` | `extension/vscode/src/test/layers.test.ts` `imports point down the layers only, and vscode is imported by the host, the UI and the activation alone` | implemented |
| ISL-9 | WHEN a file outside `webview` imports from `webview`, IT MUST import `webview/protocol.ts` only; THE files of `webview` MUST NOT import a package. | `extension/vscode/src/test/layers.test.ts` `WEBVIEW_PROTOCOL` | `extension/vscode/src/test/layers.test.ts` `imports point down the layers only, and vscode is imported by the host, the UI and the activation alone` | implemented |
| ISL-10 | THE production files MUST have no import cycle, type-only imports included. | `extension/vscode/src/test/sourceGraph.ts` `sourceCycles` | `extension/vscode/src/test/layers.test.ts` `production modules have no import cycles, including type-only dependencies` | implemented |
| ISL-11 | THE files under `host/terminal/` MUST NOT import any file of `ui` but `ui/presentation.ts`. | `extension/vscode/src/test/layers.test.ts` | `extension/vscode/src/test/layers.test.ts` `the terminal view depends on shared presentation and calls no picker or command flow` | implemented |
| ISL-12 | THE workspace extension MUST declare `extensionKind` `["workspace"]`, AND only the workspace extension host MUST connect to Facade Framework, that of its machine's Facade home. | `extension/vscode/package.json` `extensionKind`; `extension/vscode/src/host/service.ts` `activateFacade`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | none | implemented |
| ISL-13 | THE Window Component MUST declare `extensionKind` `["ui"]`, `api` `none` and no `contributes`, MUST carry no native program, AND MUST answer only its four window commands, each only WHEN the session it is given is the window's `vscode.env.sessionId`. | `extension/vscode/window/package.json`; `extension/vscode/src/host/window.ts` `activate`; `extension/vscode/src/base/windowIdentity.ts` | `extension/vscode/scripts/package.test.mjs` `the packaged window dependency runs locally, exports no API and contains no native backend or test driver`; `extension/vscode/src/test/host.activation.test.ts` `the identity command answers the current session with the persisted window token…` | implemented |
| ISL-14 | THE build MUST make exactly three bundles: `dist/extension.js` and `dist/window.js` for Node and `dist/webview/webview.js` for the browser, the only file of `dist/webview/`; EACH MUST hold every module it runs but `vscode`. | `extension/vscode/scripts/build.mjs` `builds` | `extension/vscode/scripts/package.test.mjs` `the bundled extension loads with every module it needs inside it…`, `production manifest and executable bundles include Stop and exclude integration commands and the CLI fixture…`, `the workspace host, UI host and page bundle no retired execution engine` | implemented |
| ISL-15 | THE bundles MUST NOT hold a module of 0.1.5's execution engine or `node-pty`. | `extension/vscode/scripts/build.mjs` (`bundle-graphs.json`) | `extension/vscode/scripts/package.test.mjs` `the workspace host, UI host and page bundle no retired execution engine` | implemented |
| ISL-16 | WHEN the workspace extension activates, THE root MUST first apply WIN-38 and, where WIN-38 reloads the window, start nothing else; otherwise it MUST find the Facade home, then read the 0.1.5 predecessor, then start and connect to Facade Framework, then stop the workspace's 0.1.5 agents, then open the roster, then start the terminal view, then the locations, the machines and agents watches, the panel and the terminals' environment, AND MUST set `facade.implementation` to `framework` only after all of them succeeded. | `extension/vscode/src/extension.ts` `activate`; `extension/vscode/src/host/service.ts` `reloadAfterUpdate`, `activateFacade`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | none | implemented |
| ISL-17 | WHEN the agents watch has loaded the workspace, THE extension MUST restore the workspace's Pins, then resume the 0.1.5 agents it stopped, then retire the earlier extension host's tabs once the pinned tabs have opened. | `extension/vscode/src/host/framework/index.ts` `activateFramework`; `extension/vscode/src/host/framework/terminals.ts` `FrameworkTerminals.pinnedSequenceOver` | `extension/vscode/src/test/windowTerminals.test.ts` `after pinned tabs open, retirement includes hidden and confirmed unrecreated runs` | implemented |
| ISL-18 | IF a step of activation fails, THEN THE root MUST dispose every part already made in reverse order AND MUST log the step that failed. | `extension/vscode/src/host/framework/index.ts` `activateFramework`; `extension/vscode/src/host/service.ts` `sayActivationFailed` | none | implemented |
| ISL-19 | WHEN the workspace extension deactivates, THE root MUST use one deadline for Pin restoration and the configured stop. IF recovery finishes with time remaining and the selection has targets, THE root MUST dispatch the selection once and await its receipt within that deadline. THE root MUST then dispose every part in reverse order. | `extension/vscode/src/extension.ts` `deactivate`; `extension/vscode/src/host/framework/index.ts` `activateFramework` | none | implemented |
| ISL-20 | THE extension MUST write each of its files from one island: the roster, Pin recovery, Pin restoration, URI ledger and window records from Roster and Pins; the cutover journal from the migration adapter; the window token, remembered home, owner claims and retired terminals from the Local Window Component, AND MUST NOT write `facade.json`, which Facade Framework writes (CMD-12). | `extension/vscode/src/host/framework/workspace.ts` `openFrameworkWorkspace`; `extension/vscode/src/record/workspace.ts`; `extension/vscode/src/host/legacyCutover.ts`; `extension/vscode/src/host/home.ts`; `extension/vscode/src/record/windowIdentity.ts`; `extension/vscode/src/record/ownership.ts`; `extension/vscode/src/record/windowTerminals.ts` | none | implemented |

### Island index

The interface column names what each island offers the root; [islands.json](../../../extension/vscode/islands.json) lists every
grant to every island.

| Island | Small islands and their files (`extension/vscode/src/`) | Owns | Offers the root |
| --- | --- | --- | --- |
| Root | `extension.ts`, `host/service.ts`, `host/framework/index.ts`, `ui/commands/index.ts` | Activation, the order of ISL-16 to ISL-19, the failed start's words ([WIN-15](../spec/window.md)) | None: it offers VS Code `activate` and `deactivate` |
| Migration adapter | `host/implementation.ts`, `host/legacyCutover.ts`, `host/legacyPins.ts`, `host/pins.ts`, `host/migration/supervisor.ts`, `base/ptydRegistry.ts` | Read-only queries of the 0.1.5 supervisor, the home's cutover journal, the 0.1.5 Pins it reads ([WIN-22](../spec/window.md)) | `legacyPredecessor`, `stopLegacyAgents`, `legacyPinMigration`, `LegacyMigrationSource` |
| Shared contracts | 22 files: 13 of `base/`, the 3 of `core/`, `record/paths.ts`, `host/notify.ts`, `ui/catalog.ts`, `ui/presentation.ts`, `ui/pickers/search.ts`, `ui/pickers/stepping.ts` | Plain values and small functions: errors, files, locks, names, command IDs, the one notification presentation | As each grant names |
| Facade Framework connection | Connection and reconnect: `host/framework/connection.ts`, `daemonTypes.ts`, `rpc.ts`. Typed queries and subscriptions: `base/frameworkProtocol.ts`, `host/framework/types.ts` | The connection: starting Facade Framework, hello, calls, watches, reconnects; an unavailable answer told apart from a confirmed end | `connectFramework`, `startDaemon`, `startupFailureOf`, `FACADE_PROGRAM`, `DaemonError` |
| Workspace agents | Roster and Pins: `host/framework/workspace.ts`, `record/workspace.ts`. Agent operations: `host/framework/agents.ts`, `agentFacts.ts`. Pin recovery: `host/framework/pinRestore.ts`, `legacyRecovery.ts`, `host/editorEnvironment.ts` | The workspace's agents and Pins, the agents watch, starts, stops, resumes and renames, Pin restoration | `openFrameworkWorkspace`, `FrameworkAgents`, `agentKey` |
| Terminal view | Editor tabs: `host/framework/terminals.ts`, `host/terminal/agentTerminals.ts`. Terminal data and input: `host/terminal/agentPty.ts`, `terminalColours.ts`, `base/mouseModes.ts`, `displayErases.ts`, `mouseReports.ts`, `terminalReplies.ts` | The agent tabs and their Attach views: places, pin marks, the order after a reload, keys, mouse and colors | `FrameworkTerminals`, `WindowColours` |
| Launch and locations | Directory catalog: `host/framework/catalog.ts`. Location rows: `ui/pickers/location.ts`. New Agent flow: `ui/pickers/newAgent.ts`, `launchLocation.ts`, `host/framework/environment.ts`, `host/terminals.ts`, `base/terminalEnvironment.ts` | Locations, location rows, New Agent up to the start, the terminals' environment, Install 'facade' Command in PATH | `FrameworkLocations`, `FacadeCommand`, `facadeInTerminals`, `startEnvironment` |
| Panel and pickers | Card model and filtering: `ui/model.ts`, `order.ts`, `cardView.ts`, `ui/pickers/filter.ts`. Webview: `ui/panel.ts`, `ui/commands/panel.ts`, `webview/*`. Agent pickers: `ui/pickers/framework.ts`, `ui/commands/agent.ts`, `host/framework/machines.ts`, `settings.ts`, `host/human.ts` | The cards, their order and filter, the panel's view and page, the agent pickers and card actions, the settings commands, the window's notifications | `registerPanelUi`, `facadeShell`, `entryIcon`, `frameworkSettings`, `openSettingsOf`, `WindowHuman` |
| Local Window Component | Window identity: `host/window.ts`, `host/windowComponent.ts`, `host/home.ts`, `base/windowIdentity.ts`, `record/windowIdentity.ts`, `record/ownership.ts`. Stale tab cleanup: `host/windowTerminals.ts`, `record/windowTerminals.ts` | The window's identity and Facade home, the terminal owner, closing stale tabs | `optionalTerminalOwner`, `useFacadeHome`, `homeReloadText`, `unusableHomeText`, `UnusableHome` |

### Interfaces between processes

| Between | Interface | Defined in |
| --- | --- | --- |
| The workspace extension and Facade Framework | Daemon API v1: `hello` as an editor, then calls and the watches `agents`, `machines` and `attach` | [CALL-1](../spec/interfaces/framework.md) to [CALL-14](../spec/interfaces/framework.md); [Daemon API](../../framework/spec/interfaces/daemon-api.md) |
| The workspace extension and the Window Component | The commands `facade.window.identity`, `facade.window.terminalOwner`, `facade.window.legacyInstance` and `facade.window.terminals`, uncontributed, each checking the editor session | [windowIdentity.ts](../../../extension/vscode/src/base/windowIdentity.ts); [CMD-15](../spec/interfaces/commands.md), [WIN-31](../spec/window.md), [WIN-35](../spec/window.md) |
| The workspace extension and the page | Webview messages: the host sends `state`, `outcome`, `details`, `inspected` and `scrolling`; the page sends `ready`, `act`, `inspect`, `motion` and `error`, each for its page generation | [protocol.ts](../../../extension/vscode/src/webview/protocol.ts); [VIEW-57](../spec/panel.md), [VIEW-63](../spec/panel.md) |
| The workspace extension and the editor | VS Code's public API: the panel's webview view, Quick Picks, editor terminals as Pseudoterminals, notifications, workspace state | [DEV-1](engineering.md), [DEV-2](engineering.md) |
| The window's terminals and Facade Framework | Shell, `facade`, run in a terminal of the window; the window gives its terminals `FACADE_HOME` where its Facade home is set | [TAB-39](../spec/terminals.md), [Shell](../../framework/spec/interfaces/shell.md) |
| The migration adapter and the 0.1.5 supervisor | Read-only requests to the released supervisor of the same Facade home, during the upgrade alone | [WIN-24](../spec/window.md), [WIN-26](../spec/window.md) |

### Invariants

- Every production file has one owner, and every import between owners goes through a name the map offers (ISL-1,
  ISL-2).
- Imports point down the layers and form no cycle (ISL-7, ISL-10).
- Only the workspace extension host talks to Facade Framework; no extension host runs a CLI (ISL-12, ISL-15).
- Each file of the extension folder has one writer (ISL-20).

### Change guide

- **A new file.** Add it to its owner in `extension/vscode/islands.json`; `npm test` fails until it has one (ISL-1).
- **A new import between islands.** Offer the name to the importer's owner in `interfaces`, and take the grant away
  with the last import that uses it (ISL-2). A dependency that would close a loop between medium islands goes through
  the root instead (ISL-3).
- **A new layer edge or a new use of `vscode`.** Change `MAY_IMPORT` or `MAY_IMPORT_VSCODE` in `layers.test.ts` only
  with this page's table, in the same change.
- **A new process, bundle or entry point.** Change `scripts/build.mjs`, the package checks of `scripts/package.test.mjs`,
  the entry points of `islands.test.ts`, and this page.
- **A new operation across islands.** Give it its place in the order of ISL-16 to ISL-19, wire it in the root, and
  name it here.
- **Docs.** This page, the island's own page, and the spec page of the behavior.

### Pitfalls

- **A grant nobody uses fails the test.** Removing the last import of a name means removing its grant too (ISL-2).
- **A computed `require` or `import()`.** The graph cannot follow it, so the check refuses it rather than miss an edge
  (ISL-4).
- **The Window Component as a dependency.** In a remote window VS Code activates the workspace extension before it
  installs a local dependency, and an unmet dependency blocks activation with no reload offered; the component is
  installed through the extension pack instead ([DEV-11](engineering.md)).

### Inconsistencies and open questions

- **Rules without a test.** ISL-12 and ISL-16 to ISL-20 are kept by review; no test checks the order of activation or
  which island writes a file. Options: a unit test of `activateFramework` with stand-ins that records the order of
  its calls, or review alone.
- **ISL-6 checks part of the migration adapter.** The test keeps `host/migration/` and `host/legacyCutover.ts` out of
  the Window Component and the page, not the adapter's other files (`host/implementation.ts`, `host/legacyPins.ts`,
  `host/pins.ts`, `base/ptydRegistry.ts`).
- **Reached is not called.** ISL-5 counts a file as reached when it is imported, so code that nothing calls passes:
  `AgentDeps.locations` in `host/framework/agents.ts`, which nothing reads, and the 0.1.5 supervisor's
  `conversations` request in `host/migration/supervisor.ts`, which nothing sends. Neither is behavior of 0.1.6, and
  no rule describes it.
