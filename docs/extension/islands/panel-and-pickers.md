# Panel and pickers

## Guide

Panel and pickers is what a person sees of Facade Extension beside the terminals: the [panel](../spec/panel.md) with
its cards, the [pickers](../spec/pickers.md) Filter Agents, Resume Agent, Go to Agent and Manage Machines, and the
commands on one agent - Rename, Stop, Pin and Unpin, Move Up and Move Down, Show Agent Details. It turns the facts of
the agents watch into cards, keeps their order, the selection and the filter, runs the panel's page, and opens the
editor's own Quick Picks and Input Boxes. It holds no agent and no connection: every call goes through what root gives
it, and this island decides how agents are shown and which agent a person's action is about.

`extension/vscode/islands.json` gives it three children:

- **Card model and filtering** decides every card: its state, dot, words, terminal glyph or avatar,
  folder, order, selection and filter. With grouping off it omits heading metadata and keeps separate move
  boundaries for pinned and ordinary agents. The folder order still drives Filter Agents and Location.
- **Webview** is the panel's view and its page: the view's HTML and policy, the messages with the page, the badge and
  the context keys, and the page that draws the cards.
- **Agent pickers** are Resume Agent, Go to Agent, Manage Machines and the commands on one agent, with the editor
  services root uses for the settings file, Shell's machine commands and the person's error notifications.

```mermaid
flowchart LR
    R["Root<br/>activateFramework"] -->|"registerFrameworkUi"| W
    subgraph I["Panel and pickers"]
        W["Webview<br/>registerPanelUi, PanelView"]
        C["Card model and filtering<br/>PanelModel, cardOf"]
        A["Agent pickers<br/>createAgentPickers"]
    end
    W --> C
    W --> A
    A --> C
    W <-->|"messages, each with its page generation"| P["The panel's page<br/>webview/panel.ts"]
    C -->|"Agents, LocationCatalog"| WA["Workspace agents,<br/>Launch and locations"]
    A -->|"newAgent, location rows"| L["Launch and locations"]
    A -->|"facade machine add"| S["Shell"]
```

### What it owns

- The panel's one state, `PanelModel`: the cards in order, each with what its details say, the filter, the selection
  and Done's editor layer.
- Four keys of the workspace's state, through `PanelPrefs`: `facade.panel.order`, `facade.panel.projects`, `facade.panel.selection` and
  `facade.panel.filter`. The Pins' order it changes is the roster's, which Workspace agents keeps.
- A card’s words and icon (`cardWords`, `statusOf`, `cardOf`, `tabIconOf`, `avatarOf`), its state and its dot (`cardStateOf`,
  `dotOf`).
- The webview view `facade.agents`, the page generation it answers, the activity bar's badge and the context keys of
  the selected card (`PanelView`).
- The page's own state: its scroll position and keyboard's card in the webview's saved state, the characters typed,
  folded folders, open details and menu.
- The pickers Filter Agents, Resume Agent, Go to Agent and Manage Machines, and Rename Agent's Input Box.
- An entry's icon read from `facade.json` (`entryIcon`; `entryIcons` for every card of a state at once), the opening of `facade.json` and of the editor's Settings
  (`frameworkSettings`, `openFacadeSettings`, `openSettingsOf`), the person's error and warning notifications
  (`WindowHuman`)
  and the terminal that runs Shell's `facade machine add` (`facadeShell`).

It writes no file. Where Edit in facade.json finds no `facade.json`, it reads this machine's `cli.list` first, so that
Facade Framework writes its template there ([SET-2](../../framework/spec/interfaces/settings.md)), then opens it.

### Boundaries

It never does these:

- Call Facade Framework itself. Every call goes through what root gives it: the `Agents` and `LocationCatalog` ports,
  `agent.resume_list`, a resume, `machine.rename` and `machine.remove`, and for Edit in facade.json the status that
  names the settings file and this machine's `cli.list`.
- Decide an agent's state. A card says Facade Framework's state, adding only `Reconnecting…` and Done's editor layer.
- Open or close an agent's terminal: `Agents.open` does, through Workspace agents and Terminal view.
- Change a machine. Manage Machines asks Facade Framework to rename or remove one, and runs Shell's `facade machine add`
  in a terminal to add one or sign in to one.
- Put a rule in the page. The page imports no module but its own, and other code imports only `webview/protocol.ts`
  of it.
- Send card updates to the page while the view is hidden.

### Who it talks to

| Who | How | Where it is defined |
| --- | --- | --- |
| Root | `activateFramework` calls `registerFrameworkUi` with `FrameworkUiDeps`, and uses `entryIcon`, `entryIcons`, `frameworkSettings`, `openSettingsOf`, `openFacadeSettings`, `facadeShell` and `WindowHuman` | [Interface](#interface) |
| Workspace agents | The `Agents` port: the running agents' facts and changes, the Pins and their order, open, stop, rename, pin | [Workspace agents](workspace-agents.md) |
| Launch and locations | The `LocationCatalog` port, New Agent's flow (`newAgent`) with its kept CLI lists (`CliLists`, `prefetchClis`) and the location rows (`locationItem`, `byMachine`, `nativeLook`, `badgeButton`, `placeTextOf`) | [Launch and locations](launch-and-locations.md) |
| Facade Framework connection | Nothing directly: root passes the calls it needs as functions | [Facade Framework connection](framework-connection.md) |
| The panel's page | `postMessage` both ways, each message checked by type and field | [Panel](../spec/panel.md) |
| Shell | `facade machine add` in an editor terminal, for Add Machine and Sign In | [Pickers](../spec/pickers.md) |
| VS Code | The webview view, Quick Pick, Input Box, notifications, terminals, context keys and Settings | - |

#### Depends on

- Shared code: `base/errors.ts`, `base/files.ts`, `base/frameworkProtocol.ts`, `base/json.ts`, `base/robot.ts`,
  `core/errors.ts`, `core/names.ts`, `core/ports.ts`, `host/notify.ts`, `record/paths.ts`, `ui/catalog.ts`,
  `ui/presentation.ts`, `ui/pickers/search.ts` and `ui/pickers/stepping.ts`.
- `jsonc-parser`, to read `facade.json`; Node's `crypto`, `fs`, `os` and `path`.

### How it works

**Card model and filtering**

| File | What it does |
| --- | --- |
| `core/status.ts` | `cardStateOf`: a card's state from Facade Framework's, an error first, then `Reconnecting…`, then Done's layer; `dotOf`: its dot |
| `ui/cardView.ts` | `cardWords`: every word a card says, localized; `statusOf`: its dot and second line, and the line as a screen reader hears it; `cardOf`: a card for the page; `tabIconOf` uses the terminal fonts in the single-line list, with `ROBOT_ICONS` defining the robot glyph order. `avatarOf` supplies the avatar for two-line cards |
| `ui/model.ts` | `PanelModel`: `menuLocation` resolves a Here command from its folder heading or an explicit run argument (CMD-4, PICK-58, PICK-59), the one state, when it is sent, the style and folder groups, order and selection, Done’s layer, Auto (`shownInThisWorkspace`), Filter Agents’ rows and counts |
| `ui/order.ts` | `PanelPrefs`: the order, the selection and the filter in the workspace's state; `withNew`, `atEnd`, `atStart`, `arranged`, `moved`: the two queues |
| `ui/pickers/filter.ts` | `pickFilter`: Filter Agents |

Workspace agents fires a `RunChange` for each card that arrives, leaves, is pinned, renamed or reports.
`PanelModel.changed` keeps Done's layer and the order, then `schedule` sends a state at the end of the microtask, for
every change but a report of a card the filter hides or one that leaves its card as drawn, which `sameCard` tells by
making that card alone again ([VIEW-57](../spec/panel.md)); it waits for nothing else, since Facade Framework coalesces
([MSG-50](../../framework/spec/messaging.md)). `send` computes the state with `compute`, every card's icon from one
reading of facade.json ([VIEW-16](../spec/panel.md)), and tells its listeners only where it differs from the last, by
`fingerprint`.

**Webview**

| File | What it does |
| --- | --- |
| `ui/commands/panel.ts` | `registerPanelUi`: makes the model, the view and the pickers, registers the panel's commands, does the page's actions on their card's agent (`act`), gives each card where its agent works, from memory (`placeOfRun`), and reads it for details that found none (`detailsOf`) |
| `ui/panel.ts` | `PanelView`: the webview view - its HTML and policy, the page generation it answers, the checks on the page's messages (`MESSAGES`), the badge, the context keys and the view's progress; `scrollingOf`: the list settings |
| `webview/protocol.ts` | The types both sides share: `Card`, `PanelState`, `DetailFacts`, `DetailPlace`, `Act`, `Outcome`, `Scrolling`, `Strings` |
| `webview/panel.ts` | The page: the state drawn, the empty panel, the details, the menu and its pointer, the keys, the eyes; the checks on the extension's messages (`INCOMING`) |
| `webview/dom.ts` | The page's generation, `post` and `act`, its saved browsing, a card's face, contrast, how long ago |
| `webview/cardLayout.ts` | `fitCardTop`: the first line's name, fitted |
| `webview/wheel.ts`, `webview/scrollbar.ts`, `webview/viewport.ts` | VS Code's wheel, smooth scroll and list scrollbar, ported; the correction for the editor's clip |

`draw` writes only the cards a state changed and `fitChanged` fits only the first lines that changed
([VIEW-58](../spec/panel.md), [VIEW-14](../spec/panel.md)); `outOfView` keeps the dots of cards out of view still
([VIEW-23](../spec/panel.md)), as each breathing dot is a layer the page lays out again whenever anything on it
changes. What a panel of hundreds costs is in [performance](../quality/performance.md).

`extension/vscode/media/panel.css` is the page's style sheet. The page sends `ready` with its generation as it loads;
`PanelView` makes that generation the one it answers and sends it `scrolling` and the state. Switching sidebar views
retains the page. When it becomes visible again, `PanelView` synchronizes settings and any changed state before
running queued commands (VIEW-62). An `act` is checked,
selects its card where it opens one, goes to `registerPanelUi`'s `act`, and its outcome goes back to the page that
asked.

**Agent pickers**

| File | What it does |
| --- | --- |
| `ui/pickers/framework.ts` | `createAgentPickers`: Resume Agent, Go to Agent, Manage Machines and the commands on one agent; `createFrameworkPickers`: New Agent's flow as the panel opens it |
| `ui/commands/agent.ts` | `targetOf`: the agent a command is about; `agentActions`: Rename Agent's Input Box, Stop Agent, Pin and Unpin, each failure said in one sentence |
| `host/framework/machines.ts` | `facadeShell`: an editor terminal running Shell's `facade machine add` with the window's Facade home, for Add Machine and Sign In |
| `host/framework/settings.ts` | `entryIcon`, and `entryIcons` from one reading; `frameworkSettings`: Edit in facade.json, reading this machine's `cli.list` first where the file is missing; `openFacadeSettings` and `openSettingsOf`: the editor's Settings at the extension's section; `shownFile` |
| `host/human.ts` | `WindowHuman`: one error or warning notification, offering Edit in facade.json where the settings file caused it |

## Reference

### Interface

The names other islands use, from `extension/vscode/islands.json` `interfaces`:

| File | Names | Used by |
| --- | --- | --- |
| `ui/commands/panel.ts` | `FrameworkUiDeps`, `PanelUi`, `registerPanelUi` | Root |
| `host/framework/settings.ts` | `entryIcon`, `entryIcons`, `frameworkSettings`, `openFacadeSettings`, `openSettingsOf` | Root |
| `host/framework/machines.ts` | `facadeShell` | Root |
| `host/human.ts` | `WindowHuman` | Root |

Between its children:

| File | Names | Used by |
| --- | --- | --- |
| `ui/model.ts` | `PanelModel` | Webview, Agent pickers |
| `ui/cardView.ts` | `cardWords` | Webview |
| `ui/order.ts` | `PanelPrefs` | Webview |
| `ui/pickers/filter.ts` | `pickFilter` | Webview |
| `ui/commands/agent.ts` | `FrameworkCardActions`, `targetOf` | Webview |
| `ui/pickers/framework.ts` | `FrameworkPickerDeps`, `createAgentPickers`, `createFrameworkPickers` | Webview |
| `webview/protocol.ts` | `Card`, `DetailFacts`, `DetailPlace`, `PanelState` | Card model and filtering |

What it uses of other islands:

| File | Names | Used by |
| --- | --- | --- |
| `ui/pickers/location.ts` (Launch and locations) | `badgeButton`, `byMachine`, `locationItem`, `nativeLook` | Card model and filtering |
| `ui/pickers/location.ts` (Launch and locations) | `placeTextOf` | Webview, Agent pickers |
| `ui/pickers/newAgent.ts` (Launch and locations) | `LaunchPickerDeps`, `newAgent` | Agent pickers |

Through `ui/commands/panel.ts` the island registers the commands `facade.newAgent`, `facade.resumeAgent`,
`facade.goToAgent`, `facade.manageMachines`, `facade.filter`, `facade.showAgentDetails`, `facade.renameAgent`,
`facade.stopAgent`, `facade.pinAgent`, `facade.unpinAgent`, `facade.moveUp` and `facade.moveDown`, and in the
integration build alone `facade.state`, `facade.selectRow`, `facade.openAgent` and `facade.probe`. Root registers
`facade.openSettings` with `registerFrameworkUi` and `facade.openSettingsFile` with `frameworkSettings`. `PanelView`
sets the context keys `facade.hasAgents`, `facade.agentSelected`, `facade.agentSelectedPinned`,
`facade.agentSelectedPinnable`, `facade.agentSelectedVisible`, `facade.agentSelectedCanMoveUp` and
`facade.agentSelectedCanMoveDown`. The commands and keys are those of [Commands](../spec/interfaces/commands.md), and
the workspace's state those of [Storage](../spec/interfaces/storage.md).

### Invariants

- The page imports no module but its own, and other code imports only `webview/protocol.ts` of it
  (`extension/vscode/src/test/layers.test.ts`).
- `vscode` is imported by `ui/` and `host/` files alone: `core/status.ts` and the page never import it.
- Every call to Facade Framework goes through a port or a function root gives; the island holds no connection.
- A command on one agent acts on the agent its card's menu names or, from the Command Palette, the selected card's
  agent, and never on another (`targetOf`).
- `PanelPrefs` alone reads and writes `facade.panel.order`, `facade.panel.projects`, `facade.panel.selection` and `facade.panel.filter`; a
  value it cannot read is ignored, with one line in the log for each key.
- The test commands and the page's probe exist only in the integration build (`FACADE_TEST_MODE`).

### Change guide

- **Files.** As the tables of [How it works](#how-it-works) say; `extension/vscode/media/panel.css` with the page.
- **Rules.** The cards and the page are the [panel](../spec/panel.md)'s; the pickers the
  [pickers](../spec/pickers.md)'; Rename, Stop and Pin the [workspace's agents](../spec/workspace-agents.md)'; the
  commands, menus and context keys [Commands](../spec/interfaces/commands.md)'.
- **Compatibility.** The four keys of the workspace's state are stored data, read again by the next build: a change
  of their shape follows [Storage](../spec/interfaces/storage.md), and `PanelPrefs` still reads an earlier build's
  filter.
- **Tests.** From `extension/vscode/`: `npm run compile` and `npm test`, which runs `cardView.test.ts`, `model.test.ts`,
  `order.test.ts`, `panel.view.test.ts`, `webview.test.ts` (the page in Chromium), `commands.test.ts`,
  `entryIcons.test.ts`, `pickers.test.ts`, `catalog.test.ts`, `islands.test.ts` and `layers.test.ts`. See
  [testing](../quality/testing.md).
- **Words.** `extension/l10n/`, then `node scripts/l10n.mjs export` and `node scripts/l10n.mjs check`.

Read the code in this order:

1. `ui/commands/panel.ts`: `registerPanelUi`.
2. `ui/model.ts`: `PanelModel.changed`, `send` and `compute`.
3. `ui/cardView.ts`: `statusOf` and `cardOf`; then `core/status.ts`.
4. `ui/panel.ts`: `PanelView.received`, `publish` and `html`.
5. `webview/panel.ts`: the `message` listener, `draw` and `update`.
6. `ui/pickers/framework.ts`: `createAgentPickers`; then `ui/commands/agent.ts`.

### Pitfalls

- `host/framework/settings.ts` is this island's, yet root uses it to open `facade.json`. Where the file is missing,
  `frameworkSettings` reads this machine's `cli.list` only so that Facade Framework writes its template there
  ([SET-2](../../framework/spec/interfaces/settings.md)): without that read there is no file to open.
- New Agent's flow is Launch and locations' (`newAgent`), but `createFrameworkPickers` here opens it: a change of how
  the panel opens New Agent touches both islands.
- The page and `PanelView` each check every message whole: a field added on one side only makes the other refuse the
  whole message. Change `webview/protocol.ts`, `ui/panel.ts` and `webview/panel.ts` together.
- Workspace agents decides the kind of each `RunChange`, and `PanelModel` sends no state for a `reported` change of a
  card the filter hides: `FrameworkAgents.render` reports a change of state as `reported`.
- Root also hands `PanelUi.shownInThisWorkspace`, Auto's test, to Workspace agents, which notifies an abnormal end only
  for an agent Auto shows: a change to Auto changes which ends are said.
- `webview.test.ts` needs Chromium and finds its DevTools port from a file the browser writes; it checks the page with
  the cards each test makes, not the extension's decisions.
