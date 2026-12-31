# JetBrains plugin

## Guide

The JetBrains plugin is a second client of Facade Framework beside the VS Code extension. It is written in Kotlin and
runs in the IDE process. Its code is in ten packages under `extension/jetbrain/src/main/kotlin/facade/`, and each
package is an island: it owns its files, and `extension/jetbrain/islands.json` names everything that it may use from the
others. What the plugin does is in its [rules](../spec/jetbrains.md) (JB-n).

```mermaid
flowchart TD
    root["facade<br/>windows, settings, plugin.xml"] --> panel["facade.panel<br/>the list and its actions"]
    root --> pickers["facade.pickers<br/>Filter, Resume, New Agent, machines"]
    panel --> pickers
    panel --> model["facade.panel.model<br/>rows, without Swing"]
    pickers --> model
    panel --> drawing["facade.drawing<br/>shared drawing"]
    pickers --> drawing
    model --> launch["facade.launch<br/>locations, machines, starts"]
    launch --> terminal["facade.terminal<br/>tabs and streams"]
    terminal --> workspace["facade.workspace<br/>agents, Pins, operations"]
    workspace --> framework["facade.framework<br/>the only one that knows JSON-RPC"]
    framework --> shared["facade.shared<br/>words and small ports"]
```

An arrow points at what a package uses. Packages also use those further down, and none uses one above it.

### What it owns

| Package | Files | Holds |
| --- | --- | --- |
| `facade` | `FacadeWindow.kt`, `Command.kt`, `FacadeSettings.kt`, `FacadeSchema.kt`, `ShellPath.kt`, `StripeIcon.kt` | One `Session` for each trusted project, which makes the other islands and connects them; the actions, the settings page, the schema of facade.json, the offer to put `facade` on PATH and the tool window's icon |
| `facade.panel` | `Panel.kt`, `PanelRenderer.kt`, `Commands.kt`, `DetailFacts.kt`, `Header.kt` | The list, its keyboard and pointer, the menus and what each command does |
| `facade.pickers` | `AgentPicker.kt`, `NewAgent.kt`, `MachinePicker.kt`, `LocationPicker.kt`, `Picker.kt`, `Pickers.kt` and their drawing | The one popup of a project, the searchable list, New Agent and the single-field forms |
| `facade.panel.model` | `PanelModel.kt`, `PanelRows.kt`, `FilterDraft.kt`, `ResumeRows.kt` | Which rows show and what they say, as plain values |
| `facade.drawing` | `Drawing.kt`, `RowAction.kt`, `PathHint.kt`, `ListScrollBar.kt` | What the panel and the pickers draw alike |
| `facade.launch` | `Catalog.kt`, `Locations.kt`, `Launcher.kt`, `LaunchDraft.kt`, `Machines.kt`, `SettingsFile.kt` | The known folders, checkouts and machines, a start in the exact checkout, and facade.json |
| `facade.terminal` | `Attach.kt`, `EditorTabs.kt`, `Tabs.kt`, `TerminalTab.kt`, `Icons.kt`, `WorkingLight.kt` | The tab of each agent, its stream and size, and the status dot |
| `facade.workspace` | `Workspace.kt`, `Roster.kt`, `WorkspaceStore.kt`, `ResumeSearch.kt` | The running agents, every operation on them, and what a project remembers |
| `facade.framework` | `Installation.kt`, `Framework.kt`, `Connection.kt`, `Calls.kt`, `Records.kt`, `Json.kt` | The programs in the ZIP, the socket, reconnecting, and typed calls and records |
| `facade.shared` | `Words.kt`, `Ports.kt` | Translations, notice titles and bodies, the original messages for the log and the port for the event thread |

A project remembers its Pins, order, filter, folded groups and agents in the IDE's own project preferences, one record
for each Facade home (JB-4). The plugin has no file of its own. It adds a line to a person's shell startup files only
after they confirm it (JB-26).

### Boundaries

It never does these:

- Run an agent, a CLI or Git. Facade Framework does.
- Pass the service's JSON to another package. Only `facade.framework` reads or writes it, and the others get typed
  records.
- Let a view reach the service. A view names what the person chose. `Workspace`, `Launcher` and `Machines` check it
  and ask.
- Act on an agent by name or position. An action names one run (`AgentRun`), and it stops applying once that run ends.
- Wait on the event thread, apart from the at most five seconds in which a closing project asks for its stops (JB-31).
- Start another process, apart from `facade` itself, which offers the bundled build and adds machines.

### Who it talks to

| Who | How | Where it is defined |
| --- | --- | --- |
| Facade Framework | Calls and the watches `agents`, `machines` and `attach` over its Unix socket; `facade daemon` for the offer of the bundled build; `facade machine` in a tab | [Daemon API](../../framework/spec/interfaces/daemon-api.md), JB-30, JB-33 |
| The IDE | The tool window, editor tabs, JediTerm, popups, notifications, settings, project preferences and the events for opening, closing and restarting | JB-3, JB-11, JB-25, JB-31, JB-40 |
| The VS Code extension | Nothing at run time. The two share the words, icons, schema of facade.json, the staging of Facade Framework's programs and the fake CLI | JB-22 |

### How it works

**Opening a project.** `FacadeStartup` asks for the tool window's content, which makes the `Session` without showing
the panel. `Connection.start` offers the bundled build once, connects and opens the watches. The first `agents`
snapshot fills the `Roster`. Then `Workspace.restorePins` brings the Pins back (JB-30, JB-32).

**An agent changes.** The watch gives `Connection` a typed change, `Session` passes it to `Roster` on the event thread,
`Tabs` follows names and Pins, and a timer makes the rows again at most once in 32 ms. `PanelModel` makes all of them,
and the list repaints from the first row that changed to the last (JB-5).

**A person acts.** `Commands` or a picker names the run, the folder or the machine. `Workspace`, `Launcher` or
`Machines` checks that it still exists and asks through a `Link`, which holds the request while the plugin is
disconnected and turns a failure into a notice (JB-30, JB-34).

**A terminal.** `EditorTabs` opens the tab. Once it is laid out, `Attach` watches the agent with the tab's size and
feeds JediTerm. If the connection or the machine is lost, the tab stays, and `Attachments` asks again (JB-33, JB-41).

**Closing.** `Session.stopWithProject` tells a restart from a close. `Workspace.close` sends one stop request for
matching agents in the roster. It sends a separate request for each pending start or resume that completes and meets the
same criteria (JB-31).

## Reference

### Interface

`extension/jetbrain/islands.json` is the interface. `uses` lists the types and top-level functions that each package may
use from another, and `byFile` lists the operations that only one file may call, such as `Workspace.stop` from
`Commands.kt`. [IslandsTest](../../../extension/jetbrain/src/test/kotlin/facade/IslandsTest.kt) reads the compiled classes
and fails on a file without an owner, a use that is not listed, a listed use that nothing needs, a cycle between packages
or files and code that nothing registered in `plugin.xml` reaches. It also fails on Swing or the IDE's API in
`facade.framework`, `facade.workspace`, `facade.launch`, `facade.panel.model` and `facade.shared`, and on the socket or the
service's JSON outside `facade.framework` (JB-21).

The types that carry most of it:

| Type | Package | What it is |
| --- | --- | --- |
| `Link<Calls>` | `facade.framework` | The current connection, seen as only the calls that a package needs. `ask` waits for a connection and repeats what is safe to repeat |
| `AgentCalls`, `LaunchCalls`, `MachineCalls`, `TerminalCalls` | `facade.framework` | The typed operations, a slice for each package |
| `AgentRecord`, `AgentRef`, `AgentRun`, `Folder` | `facade.framework` | An agent, its lasting reference, one run of it, and a folder on one machine |
| `Roster`, `Workspace`, `WorkspaceStore` | `facade.workspace` | The agents, the operations on them and what the project remembers |
| `Tabs`, `TabStrip` | `facade.terminal` | Which agent has which tab, and the IDE's side of it |
| `Catalog`, `Launcher`, `Machines` | `facade.launch` | Known locations and machines, starts, and saved connections |
| `PanelModel`, `PanelState` | `facade.panel.model` | The rows of the panel as values |

### Invariants

- State belongs to the event thread. Work off it returns through `Post`, which drops it once the project has closed.
- Each trusted project manages one service connection and at most one top-level picker. A picker can open a child menu.
- A machine and an agent ID together name an agent. Neither a name nor an address does.
- If the plugin cannot save a Pin change made in the editor, it restores the previous tab state (JB-11).
- A list from the service replaces what the roster had for that machine. It never removes a Pin.

### Change guide

- **Files.** The package that owns the behavior in the table above. A new use of another package needs a line in
  `islands.json`; a use that is gone needs its line removed. `./gradlew test` names both.
- **Texts.** In `extension/l10n/` where VS Code has the same text, else in `extension/jetbrain/compact/strings.json`,
  in all twelve languages. `WordsTest` checks them.
- **Tests.** A unit test beside the package in `src/test`. A journey in `src/ideTest` for what crosses the IDE,
  Facade Framework and a CLI ([testing](../quality/testing.md#jetbrains)).
- **Rules.** Name the code and the check of a changed rule. `RulesTest` fails if either is gone (JB-21).
- **Docs.** The rule in [JetBrains](../spec/jetbrains.md) first, then the plugin's
  [guide](../../../extension/jetbrain/README.md) where a person sees the change.

Read the code in this order: `FacadeWindow.kt` `Session`, `Connection.kt`, `Workspace.kt`, `Tabs.kt` with `Attach.kt`,
`PanelModel.kt`, `Panel.kt`, `Pickers.kt` with `Picker.kt`.

### Pitfalls

- The IDE closes a project in one event. Whatever asks the service there must finish within it.
- JediTerm differs between IDE versions. Try a change to the terminal in the oldest supported IDE and in the newest one
  (JB-41, JB-43).
- The IDE's pinned tab and the plugin's Pin are two records of one fact. Only `Tabs` and `EditorTabs` keep them alike.
- An accepted stop ends an agent in the `agents` watch at once, while `agent.inspect` still says that it runs (DAPI-13).
- A class that `plugin.xml` names must be public. Everything else is `internal`.
