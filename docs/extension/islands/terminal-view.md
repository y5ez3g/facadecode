# Terminal view

## Guide

The Terminal view island shows each agent's terminal in an editor tab. It opens the tab where the person asks, draws
the agent's screen from Facade Framework's Attach, sends the person's keys back, keeps the tab's pin mark in step with
the agent's Pin and reopens the pinned agents' tabs after a reload. It is its own island because the editor's tabs,
groups and focus follow rules of their own, which no other part of Facade Extension should need to know. What the tabs
do for the person is [Terminals](../spec/terminals.md); this page says how the code does it. Folder
`extension/vscode/src/host/terminal/`, with `extension/vscode/src/host/framework/terminals.ts` and four files of
`extension/vscode/src/base/`.

It has two parts, as `extension/vscode/islands.json` names them:

- **Editor tabs**: `host/framework/terminals.ts` and `host/terminal/agentTerminals.ts`. The tabs, their identity, the
  focus, pin marks, copies, the reopening after a reload, and each tab's Attach watch.
- **Terminal data and input**: `host/terminal/agentPty.ts`, `base/terminalReplies.ts`, `base/mouseModes.ts`,
  `base/displayErases.ts`, `base/mouseReports.ts` and `host/terminal/terminalColours.ts`. What a tab draws and what
  of the person's input reaches the CLI.

```mermaid
flowchart LR
    agents["Workspace agents<br/>FrameworkAgents"] -->|openPair, bind, reveal, pin, openPinned| ft["FrameworkTerminals<br/>one Pair per agent"]
    ft -->|activated, tab pin, marked close| agents
    ft --> at["AgentTerminals<br/>tabs, focus, marks"]
    at --> pty["AgentPty<br/>one per tab"]
    ft <-->|watch attach, attach.resize, agent.type| link["Facade Framework connection<br/>FrameworkLink"]
    at <-->|tabs, groups, terminals, commands| editor["The editor"]
    pty <-->|screen, keys, size| editor
    at -->|facade.window.terminals| wc["Window Component"]
```

### What it owns

- One `Pair` for each agent this window has attached: its facts, its `AgentTerminal`, its target, whether its
  machine is reachable, and its `View` while the tab is open: the watch, the decoder, the output count, the resize
  function of the watch, and whether it is drawn or disconnected.
- One `TerminalEntry` for each agent's tab: the editor's `Terminal` and `Tab`, the mark seen and the mark wanted, the
  group it opens in, whether it opens behind the person's work or in its turn after a reload.
- The queue of marks still to go on, the lane that runs them one at a time, and what Facade Extension's own actions
  are expected to bring to the front.
- The copies of agent tabs being replaced by ordinary terminals.
- Where each agent's tab is: the workspace state key `facade.tabPlaces`.
- For each tab: the mouse modes written to it, the last measured mouse report, the questions written to it, and the
  names it gave the tab.
- The window's terminal colors, `WindowColours`.

### Boundaries

It never does these:

- Start, stop, resume or rename an agent. It tells Workspace agents what the person did on a tab, and they act.
- Save or remove a Pin. It reports a tab's pin, unpin and marked close; Workspace agents save the Pin.
- Read or write Facade Framework's records. It watches a screen and types; nothing else goes on the wire from here.
- Compose an environment or install the `facade` command: that is the New Agent flow's (`base/terminalEnvironment.ts`,
  `host/terminals.ts`, `host/framework/environment.ts`), as [Terminals](../spec/terminals.md) describes.
- Close a stale tab of an earlier extension host: it registers its tabs, and the Window Component closes stale ones.
- Use a tab's title to tell which agent it shows.

### Who it talks to

| Who | How | Where it is defined |
| --- | --- | --- |
| Workspace agents (`host/framework/agents.ts` `FrameworkAgents`) | Calls on `FrameworkTerminals`; its events back | [Interface](#interface) |
| Facade Framework connection (`host/framework/types.ts` `FrameworkLink`) | `watchAttach`, `notify('agent.type')`, `connected` | [Daemon API](../../framework/spec/interfaces/daemon-api.md) |
| Root (`host/framework/index.ts` `activateFramework`) | Builds `WindowColours` and `FrameworkTerminals`; wires the panel's motion preference to `systemMotion` | [Interface](#interface) |
| The Window Component | The command `facade.window.terminals`: `activate`, `begin`, `finish`, `cancel`, `retire` | `extension/vscode/src/base/windowIdentity.ts` `TerminalRegistration` |
| The editor | Pseudoterminals, `window.tabGroups`, terminal events, workbench commands | VS Code's extension API |

#### Depends on

- Shared code: `base/async.ts` `timeout`; `base/errors.ts` `messageOf`; `base/frameworkProtocol.ts` `AgentRef`,
  `DaemonTopics`; `base/tabSpinner.ts` `SPINNER_FRAMES`, `spunName`; `core/names.ts` `repeatedNames`; `core/ports.ts`
  `Disposable`, `PairFacts`, `RunId`; `ui/presentation.ts` `cliTerminalIcon`.
- Other islands: Facade Framework connection's `FrameworkLink`, `ResizeAttach`, `encodeTerminalInput`; Window
  identity's `TERMINAL_REGISTRATION_MS`, `TerminalOwner`, `TerminalRegistration`, `WINDOW_TERMINALS_COMMAND`.

### How it works

| File | What it does |
| --- | --- |
| `host/framework/terminals.ts` | `FrameworkTerminals`: one `Pair` per agent; each open tab's Attach view (`watchAttach`, `snapshot`, `change`, `redraw`, `input`, `resize`, `suspend`); tab titles from the cards; a busy tab's spinner (`spin`); `facade.tabPlaces`; the opening failures (`TerminalAgentError`). |
| `host/terminal/agentTerminals.ts` | `AgentTerminals`: the editor's terminals and tabs, which tab is whose, showing a tab and making its group active, pin marks, copies of tabs, the pinned tabs' turns after a reload, registrations with the Window Component. |
| `host/terminal/agentPty.ts` | `AgentPty`: the `Pseudoterminal` of one tab. It draws a screen, writes output, sets the grid, writes the lost-connection line, names the tab, keeps a title the person gave the tab (`shown`), and filters the person's input. |
| `base/terminalReplies.ts` | `TerminalReplies`: which answers of the editor's terminal reach the CLI, and the colors they teach. |
| `base/mouseModes.ts` | `MouseModes`: leaves out mouse settings that would change nothing in the tab. |
| `base/displayErases.ts` | `DisplayErases`: writes each full display erase to the tab as an erase in place. |
| `base/mouseReports.ts` | `MouseReports`: gives an unmeasured mouse report the last measured position. |
| `host/terminal/terminalColours.ts` | `WindowColours`: the window's foreground, background and cursor, reported or by theme kind. |

**Opening.** Workspace agents call `openPair` with `hidden: true`, which makes the `Pair` and its `AgentPty` without a
tab, then `bind` with the agent's reference, which gives the `AgentPty` a `ScreenBinding`. `reveal` opens the tab in
the active group, or shows an open one and makes its group active; `openPinned` opens a pinned agent's tab in its turn
after a reload. Where the Window Component answers, each opening is registered first (`begin`, then `finish` once the
editor reports the terminal open), one at a time; without it the tab opens at once. The editor opens the
`Pseudoterminal`, `AgentPty.open` asks the tab its colors and calls `take`, and `take` asks for the screen through
`watchScreen`, which `FrameworkTerminals.openView` answers by starting the watch. `attached` resolves once the first
snapshot is drawn.

**The view.** A tab's view moves between these states:

```mermaid
stateDiagram-v2
    [*] --> Waiting: the tab opens, watch attach sent
    Waiting --> Drawn: snapshot of a running agent
    Waiting --> Failed: snapshot of an ended agent, removed, refused
    Drawn --> Disconnected: watch disconnected, a key not sent, machine unreachable
    Disconnected --> Drawn: a new snapshot
    Drawn --> Ended: exit
    Drawn --> [*]: the tab closes - the watch ends
    Disconnected --> [*]: the tab closes
```

Keys go out only while `Drawn`. `Disconnected` writes the lost-connection line once. A watch that ends `unavailable`
is tried again after 250 ms while the machine is reachable; `setReachable` starts a new one when it becomes reachable.

**Tab identity.** `AgentTerminals` never trusts a `Tab` object for long: the editor may replace them all. It learns a
tab from three reports: a terminal tab that opens while exactly one of its terminals waits for its tab (`tabsChanged`);
the active tab and the active terminal changing within 250 ms of each other (`correlate`); and an agent's tab closing
while its terminal stays open, matched with the one terminal tab that opens within 1 s (`movedOut`). `groupsChanged`
follows the groups' numbers as groups open and close, and finds the active group's front again after a rebuild.

**Marks.** A Pin change calls `pin`, which sets the mark wanted. `applyPin` queues it, and `markQueue` runs the queue
in `inLane`, one at a time, after `quiet` has waited for no tab of Facade Extension's to be opening. `markOne` marks the
active group's front where it is; otherwise it borrows the focus (`borrow`, which mutes every `AgentPty`), brings the
tab to the front with `focusColumn`, runs Pin Editor or Unpin Editor in `applyMark`, and gives back with `giveBack`
and `refront`, unless the person moved meanwhile (`noteFront` counts their moves). `expect` and `expectedFront` tell
Facade Extension's own front changes from the person's.

**After a reload.** `openPinned` opens each pinned tab with `openInTurn`: it opens in front of its group, nothing it
covers is shown again (`uncover` skips it), and no activation moves the panel's selection while a turn is on
(`inTurn`). `markOpened` puts the mark on there, nothing given back, and keeps the tab as the last opened. Once all
are open, Workspace agents call `pinnedOpened` once (`restorePins`, and `recoverLegacyPins` for an earlier version's
Pins recovered later), and `turnsOver` selects the last opened tab's card, or leaves the selection as it was where none
opened. Then `pinnedSequenceOver` asks the Window Component to retire the earlier extension host's tabs.

## Reference

### Interface

What other islands use, as `extension/vscode/islands.json` lists it:

| Name | File | Used by | What it is |
| --- | --- | --- | --- |
| `FrameworkTerminals` | `host/framework/terminals.ts` | Agent operations, Root | The window's agent tabs. Methods: `openPair`, `bind`, `setReachable`, `reveal`, `attached`, `openPinned`, `pinnedOpened`, `pinnedSequenceOver`, `setLabels`, `rename`, `pin`, `spin`, `isOpen`, `removePair`, `exited`, `systemMotion`, `dispose`. Events: `onDidActivate`, `onDidPinTab`, `onDidCloseMarkedTab` |
| `TerminalAgentError` | `host/framework/terminals.ts` | Agent operations | An opening's failure because the agent `ended` or was `removed` |
| `WindowColours` | `host/terminal/terminalColours.ts` | Editor tabs, Root | `current`, `currentHex`, `learn`, `onDidChange` |
| `AgentPty`, `ScreenBinding` | `host/terminal/agentPty.ts` | Editor tabs | The tab's pseudoterminal and the binding to an Attach |

`FrameworkTerminals` options: `media`, `icon` (a CLI's icon from the settings file), `log`, `colours`, `terminalOwner`
(the Window Component's claim, where there is one), `viewer` (the name an Attach gives) and `places` (the workspace
state).

What it calls outside itself:

| Call | Where |
| --- | --- |
| `watch attach` with `target`, `viewer`, `keep_scrollback`, `size`; `attach.resize` with `size` and `colors` | `FrameworkTerminals.watchAttach`, `FrameworkTerminals.resize` |
| `agent.type` with `input: {kind: 'raw'}` | `FrameworkTerminals.input` |
| `workbench.action.pinEditor`, `workbench.action.unpinEditor` | `AgentTerminals.applyMark` |
| `workbench.action.focusFirstEditorGroup` to `focusEighthEditorGroup`, `focusNextGroup`, `focusPreviousGroup` | `AgentTerminals.focusColumn` |
| `workbench.action.openEditorAtIndex1` to `9`, `lastEditorInGroup`, `vscode.open`, `vscode.diff`, `vscode.openWith` | `AgentTerminals.refront` |
| `facade.window.terminals` (`begin`, `activate`, `finish`, `cancel`, `retire`) | `AgentTerminals.createRegistered`, `AgentTerminals.retirePredecessor` |
| `window.createTerminal` with `pty`, `iconPath`, `location.viewColumn`, `isTransient: true` | `AgentTerminals.createTerminal`, `AgentTerminals.toShell` |

The workspace state `facade.tabPlaces` maps an agent's key to `{"column": n}` or `"hidden"`.

### Invariants

- One `Pair`, one `TerminalEntry` and one `AgentPty` per agent in a window; an agent's tab is found by its terminal
  object, never by a name.
- A watch exists only while its tab is open; closing the tab disposes it, and every callback checks that its view and
  watch are still current.
- Keys reach `agent.type` only from a drawn view of a running agent, and none while a mark borrows the focus.
- One mark at a time, through one lane, whoever asks.
- `dispose` removes each agent before it disposes the agent's terminal, so no close of its own reads as the person's.
- Nothing here signals or ends a CLI.

### Change guide

- **Files.** The table in [How it works](#how-it-works) says what each file does. The behavior is
  [Terminals](../spec/terminals.md); change its rules first.
- **Tests.** `npm test` from `extension/vscode/`: `frameworkTerminals.test.ts`, `agentPty.test.ts`, `mouseModes.test.ts`,
  `displayErases.test.ts`, `mouseReports.test.ts`, `host.frameworkAgentPins.test.ts`, `host.frameworkAgentSpin.test.ts`,
  `host.frameworkPinRestore.test.ts`, `entryIcons.test.ts`.
  The tab journeys run in a real
  editor: `FACADE_IT_ONLY=journeys` and `FACADE_IT_ONLY=pins npm run test:integration`. `FACADE_IT_ONLY=probe` records
  how the editor's focus commands behave, as evidence, not as a gate.
- **The editor.** Each workbench command above is a documented, user-bindable one. An internal command or a proposed
  API is no option ([DEV-1](engineering.md)).

Read the code in this order:

1. `host/framework/terminals.ts`: `openPair`, `bind`, `openView`, `watchAttach`, `snapshot`, `suspend`.
2. `host/terminal/agentPty.ts`: `open`, `take`, `draw`, `handleInput`, `tabName`, `shown`.
3. `host/terminal/agentTerminals.ts`: the constructor's handlers, `create`, `createTerminal`, `tabsChanged`, `match`,
   then `pin`, `markOne`, `giveBack`, then `openInTurn`, `markOpened`, `turnsOver`.

### Pitfalls

- `FrameworkTerminals.exited` and `AgentTerminal.hide` have no caller in 0.1.6.
- Workspace agents decide when a tab spins, from the card's dot (`host/framework/agents.ts` `busy`); this island only
  turns the frames (`FrameworkTerminals.spin`, `AgentPty.spin`) and holds one still under reduced motion.
- The editor may give every group and tab new objects without a tab event. Hold no `Tab` across events without
  `currentTab` or a check in `tabGroups.all`.
- The editor sets the active terminal before it shows that terminal's tab. `inFront` trusts the active terminal only
  where the agent's own tab is gone.
- A focus command for a group that does not exist makes one. `focusColumn` checks first and closes an empty group a
  command made.
- The editor's Pin Editor acts on whatever is in front when it runs. `applyMark` checks before and undoes after.
- `AgentTerminals` starts with marks held until `finishRestore`, or for 60 s at most.
