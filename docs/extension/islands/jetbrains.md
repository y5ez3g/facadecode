# JetBrains plugin

Find the package responsible for a JetBrains action and the boundaries it must respect.
Use [JB rules](../spec/jetbrains/rules.md) for behavior and [testing](../quality/testing.md#jetbrains) to exercise it.

Each package under `extension/jetbrain/src/main/kotlin/facade/` owns one island. Check the map
before calling another package (JB-21).

## What it owns

| Package | Responsibilities |
| --- | --- |
| `facade` | One `Session` per trusted project to create and connect the other islands, plus IDE actions, the settings page, the `facade.json` schema, the prompt to add `facade` to PATH and the tool window icon |
| `facade.panel` | The agent list, keyboard and pointer input, menus and command handling |
| `facade.pickers` | One popup per project, the searchable list, New Agent and single-field forms |
| `facade.panel.model` | Which rows show and what they say, as plain values |
| `facade.drawing` | Shared drawing code, including the scroll bars in the panel, Details and pickers, and the clickable area of each row button |
| `facade.launch` | Known folders, checkouts and machines, launching agents in the selected checkout, and `facade.json` settings |
| `facade.terminal` | The tab of each agent, its stream and size, and the status dot |
| `facade.workspace` | The running agents, every operation on them, and what a project remembers |
| `facade.framework` | The programs in the ZIP, the socket, reconnecting, and typed calls and records |
| `facade.shared` | Translations, notice titles and bodies, the original messages for the log and the port for the event thread |

A project remembers its Pins, order, filter, folded groups and agents in the IDE's own project preferences, one record
for each Facade home (JB-4). The plugin has no file of its own. It adds a line to a person's shell startup files only
after they confirm it (JB-26).

## Boundaries

It never does these:

- Run an agent, a CLI or Git. Facade Framework does.
- Pass the service's JSON to another package. Only `facade.framework` reads or writes it, and the others get typed
  records.
- Let a view reach the service. A view names what the person chose. `Workspace`, `Launcher` and `Machines` check it
  and ask.
- Act on an agent by name or position. An action names one run (`AgentRun`), and it stops applying once that run ends.
- Wait on the event thread, apart from the at most five seconds in which a closing project asks for its stops (JB-31).
- Start another process, apart from `facade` itself, which offers the bundled build and adds machines.

## Who it talks to

| Who | How | Where it is defined |
| --- | --- | --- |
| Facade Framework | Calls and the watches `agents`, `machines` and `attach` over its Unix socket; `facade daemon` for the offer of the bundled build; `facade machine` in a tab | [Daemon API](../../framework/spec/interfaces/daemon-api.md), JB-30, JB-33 |
| The IDE | The tool window, editor tabs, JediTerm, popups, notifications, settings, project preferences and the events for opening, closing and restarting | JB-3, JB-11, JB-25, JB-31, JB-40 |
| The VS Code extension | Nothing at run time. The two share the words, icons, schema of facade.json, the staging of Facade Framework's programs and the fake CLI | JB-22 |

## Which order matters

Open the project connection even with the panel hidden. Restore Pins only after the first agent
snapshot. Apply changes on the event thread and check the original target again before acting
(JB-5, JB-30, JB-32, JB-34).

Wait for tab layout before Attach so the CLI sees the right size. Keep the tab through a lost
connection and attach again when possible (JB-33, JB-41).

Distinguish an IDE restart from project close. On close, stop matching roster members together.
Handle each matching start or resume that completes later separately (JB-31).

## Interface

Check `uses` for permitted names and `byFile` for grants restricted to one caller in the
package map (`extension/jetbrain/islands.json`). The compiled dependency check rejects
unused grants, cycles and code unreachable from plugin registration. Keep the IDE and Swing out
of protocol, workspace, launch, panel model and shared code. Keep socket and JSON handling in the
Framework package (JB-21).

## Invariants

- State belongs to the event thread. Work off it returns through `Post`, which drops it once the project has closed.
- Each trusted project manages one service connection and at most one top-level picker. A picker can open a child menu.
- A machine and an agent ID together name an agent. Neither a name nor an address does.
- If the plugin cannot save a Pin change made in the editor, it restores the previous tab state (JB-11).
- A list from the service replaces what the roster had for that machine. It never removes a Pin.

## Change guide

- **Files.** The package that owns the behavior in the table above. A new use of another package needs a line in
  `islands.json`; a use that is gone needs its line removed. `./gradlew test` names both.
- **Texts.** In `extension/l10n/` where VS Code has the same text, else in `extension/jetbrain/compact/strings.json`,
  in all twelve languages. `WordsTest` checks them.
- **Tests.** A unit test beside the package in `src/test`. A journey in `src/ideTest` for what crosses the IDE,
  Facade Framework and a CLI.
- **Rules.** Keep the source file and test file or manual check for each rule accurate (JB-21).
- **Docs.** Update `../spec/jetbrains/rules.md` first, then the
  [plugin guide](../../../extension/jetbrain/README.md) if the change is visible to users.

## Pitfalls

- The IDE closes a project in one event. Whatever asks the service there must finish within it.
- JediTerm differs between IDE versions. Try a change to the terminal in the oldest supported IDE and in the newest one
  (JB-41, JB-43).
- The IDE's pinned tab and the plugin's Pin are two records of one fact. Only `Tabs` and `EditorTabs` keep them alike.
- An accepted stop ends an agent in the `agents` watch at once, while `agent.inspect` still says that it runs (DAPI-13).
- A class that `plugin.xml` names must be public. Everything else is `internal`.
