# Commands

## Guide

Facade Extension's commands are how a person acts on agents from VS Code: its view's title bar, its `…` menu, a
card's menu and buttons, the Command Palette and the Settings page all run them. This document is their contract:
every command the extension contributes, its ID and title, where it is offered and when, what it acts on, the
context keys behind those conditions, the settings `facade.home`, `facade.stopAgentsOnWindowClose`, `facade.agentListStyle` and `facade.groupAgentsByFolder`, the schema it gives `facade.json`, the commands
its two parts call between them, and the commands only the integration build has. What each command does is the rule
its row names. People bind keys to these IDs and call them from their own settings, so an ID, a title or an argument
here changes only as a published contract does ([DEV-9](../../islands/engineering.md)).

```mermaid
flowchart LR
    TB["view title bar"] --> NA["New Agent..."]
    TB --> RA["Resume Agent..."]
    TB --> FA["Filter Agents..."]
    MM["… menu"] --> IC["Install 'facade' Command in PATH..."]
    MM --> MA["Manage Machines..."]
    MM --> OS["Open Settings"]
    CM["card menu"] --> AG["Rename Agent..., Move Up,<br/>Move Down, Stop Agent"]
    CP["Command Palette"] --> ALL["every command but<br/>Edit in facade.json"]
    SP["Settings page link,<br/>notifications, New Agent row"] --> EF["Edit in facade.json"]
```

### Rules

**The catalog**

1. **CMD-1** Facade Extension contributes exactly twenty commands. Each has one `facade.` ID and one title, in the
   category `Facade Code`, and the same words wherever it appears: the palette, a menu, a button, a picker row or
   the Settings page.
2. **CMD-2** The view's title bar shows Filter Agents..., Resume Agent... and New Agent..., in that order, as icons.
   All three appear together once Facade Framework is ready; while the window starts, none of them shows.
3. **CMD-3** The view's `…` menu holds Install 'facade' Command in PATH... while it is offered, then Manage Machines...
   once Facade Framework is ready, then, after a line, Open Settings, always.
4. **CMD-4** The single-line list menu starts with Show Agent Details. Both card styles offer Pin or Unpin where available,
   then Rename Agent..., available moves and a separate Stop Agent. Only folder headings offer New Agent Here...
   and Resume Agent Here... (PICK-58, PICK-59), followed by available moves and Stop All in This Group.
   Pinned offers only Stop and Unpin All. Menu commands use the card's `run_id` or heading's `projectKey` (VIEW-44).
5. **CMD-5** The Command Palette offers each command under the condition the table below gives. It never offers
   Edit in facade.json, the Here commands or the folder heading commands.
6. **CMD-6** Until Facade Framework is ready, only Open Settings is offered. In a window whose
   Facade Framework could not start, every command says why again, as the startup failure's notification does
   ([WIN-18](../window.md)).

**Targets and context**

7. **CMD-7** A single-agent command available in the palette acts on the card its argument names or, when
   given no argument, on the selected card. A card that is no longer there makes it do nothing, and an argument of another
   shape is refused; it never acts on another card.
8. **CMD-8** The extension contributes no key bindings. Every command can be bound in Keyboard Shortcuts; F2 in the
   panel is the panel's own key for Rename Agent... ([VIEW-54](../panel.md)).
9. **CMD-9** The extension sets its context keys from the panel's state, each only when it changes.

**Settings**

10. **CMD-10** Open Settings opens VS Code's Settings at the extension's section, `Facade Code`, on the User tab in a
    local window and on the Remote tab in a remote one. In a remote window whose Settings open as JSON, it opens
    `facade.json` instead, as Edit in facade.json does.
11. **CMD-11** Edit in facade.json opens the settings file that this window's Facade Framework names, in an editor
    tab of its own.
12. **CMD-12** Where that file is still missing, Edit in facade.json first asks Facade Framework for this machine's
    CLIs, so that Facade Framework writes its commented template, and then opens the file. The extension writes no
    file itself. Each failure gives its reason and a next step.
13. **CMD-13** `facade.home` is a machine setting holding a path, shown as
    `~/.facade` when unset. The next setting, `facade.stopAgentsOnWindowClose`, has window scope and offers `workspaceanddescendants` (default), `workspace`, `auto`, and `none` in that order (WIN-21).
    The window setting `facade.agentListStyle` shows `Single-line list` (`session`, default) and `Two-line cards`
    (`contact`). The labels describe the layout while the stored values remain compatible (VIEW-11).
    The window checkbox `facade.groupAgentsByFolder` defaults to true and switches grouping immediately
    in either style (VIEW-41). There is no setting for CLIs, models, waits, tools or worktrees.
14. **CMD-14** The extension gives every file named `facade.json` the schema `media/settings.schema.json`, which
    checks the file as Facade Framework reads it ([settings](../../../framework/spec/interfaces/settings.md)) while
    it is typed. The editor uses the schema for its language, falling back to English. Only descriptions, completion labels and validation messages are localized. All languages share the same keys, defaults, validation rules and snippet bodies.

**Commands that are no person's**

15. **CMD-15** The workspace extension and the Window Component call each other through four commands that no menu or
    palette shows. Each answers only for the window's own editor session.
16. **CMD-16** Four test commands exist only in the integration build: no manifest lists them and no shipped bundle
    holds them.

### The commands

"Ready" is Facade Framework ready for this window: the context key `facade.implementation` is `framework` (CMD-6).

| Title | ID | Title bar | `…` menu | Card | Command Palette | Behavior |
| --- | --- | --- | --- | --- | --- | --- |
| New Agent... | `facade.newAgent` | Ready, icon `$(facade-new-agent)` | - | - | Ready | [PICK-15](../pickers.md) |
| Resume Agent... | `facade.resumeAgent` | Ready, icon `$(history)` | - | - | Ready | [PICK-30](../pickers.md) |
| Filter Agents... | `facade.filter` | Ready, icon `$(list-filter)` | - | - | Ready | [PICK-1](../pickers.md) |
| Go to Agent... | `facade.goToAgent` | - | - | - | Ready | [PICK-41](../pickers.md) |
| Rename Agent... | `facade.renameAgent` | - | - | Menu | A card is selected | [AGENT-10](../workspace-agents.md) |
| Stop Agent | `facade.stopAgent` | - | - | Menu | A card is selected | [AGENT-12](../workspace-agents.md) |
| Pin Agent | `facade.pinAgent` | - | - | - | The selected card can be pinned and is not | [AGENT-17](../workspace-agents.md) |
| Unpin Agent | `facade.unpinAgent` | - | - | - | The selected card is pinned | [AGENT-17](../workspace-agents.md) |
| Show Agent Details | `facade.showAgentDetails` | - | - | - | The selected card is shown | [VIEW-37](../panel.md) |
| Move Up | `facade.moveUp` | - | - | Menu, where it can move up | The selected card can move up | [VIEW-42](../panel.md) |
| Move Down | `facade.moveDown` | - | - | Menu, where it can move down | The selected card can move down | [VIEW-42](../panel.md) |
| Manage Machines... | `facade.manageMachines` | - | Ready | - | Ready | [PICK-47](../pickers.md) |
| Install 'facade' Command in PATH... | `facade.installCommand` | - | While offered | - | While offered | [TAB-42](../terminals.md) |
| Open Settings | `facade.openSettings` | - | Always | - | Always | CMD-10 |
| Edit in facade.json | `facade.openSettingsFile` | - | - | - | Never | CMD-11 |
| Move Up | `facade.moveProjectUp` | - | - | Folder heading with a preceding group | Never | [VIEW-42](../panel.md) |
| Move Down | `facade.moveProjectDown` | - | - | Folder heading with a following group | Never | [VIEW-42](../panel.md) |
| New Agent Here... | `facade.newAgentHere` | - | - | Folder heading | Never | [PICK-58](../pickers.md) |
| Resume Agent Here... | `facade.resumeAgentHere` | - | - | Folder heading | Never | [PICK-59](../pickers.md) |
| Stop All in This Group | `facade.stopProjectAgents` | - | - | Folder heading | Never | [VIEW-44](../panel.md) |
| Stop and Unpin All | `facade.stopPinnedAgents` | - | - | Pinned heading | Never | [VIEW-44](../panel.md) |

The same actions have other ways in, which do not run these commands but do what they do:

| Action | Also from |
| --- | --- |
| New Agent... | The panel's empty states ([VIEW-7](../panel.md)) |
| Resume Agent... | The empty panel ([VIEW-7](../panel.md)) |
| Rename Agent... | F2 on the panel's card ([VIEW-54](../panel.md)) |
| Pin Agent, Unpin Agent | The card's menu ([VIEW-21](../panel.md)) |
| Show Agent Details | The card's ⓘ ([VIEW-32](../panel.md)) |
| Open Settings | New Agent's `Open Settings` row ([PICK-20](../pickers.md)); the notification of an unusable `facade.home` opens the same tab at that setting ([WIN-6](../window.md)) |
| Edit in facade.json | The link in `facade.home`'s description; an error notification the settings file caused ([EXT-11](../overview.md)); the warning New Agent shows for a problem of the settings file ([PICK-20](../pickers.md)) |

Each menu groups its items as the editor draws groups, with a line between groups:

| Menu | Groups, in order |
| --- | --- |
| Title bar | Filter Agents..., Resume Agent..., New Agent... |
| `…` | Install 'facade' Command in PATH..., Manage Machines...; then Open Settings |
| Single-line list | Show Agent Details, Pin Agent or Unpin Agent when applicable, Rename Agent..., then available moves and Stop Agent |
| Two-line cards | Pin Agent or Unpin Agent when applicable, Rename Agent..., then available moves and Stop Agent |
| Folder heading | New Agent Here..., Resume Agent Here..., available moves, then Stop All in This Group |
| Pinned heading | Stop and Unpin All |

### Targets

New Agent Here... and Resume Agent Here... take the folder heading's `projectKey`. Existing key bindings can
also pass a live `run_id` to target that agent's exact working folder on its machine.
A missing or expired target and the Pinned heading do nothing. Neither command uses the current selection.

A card's menu gives its command the card it was opened on, as `{ "run_id": "<machine ID>/<agent number>" }`. The same
argument works from a key binding of the person's own. Without an argument, a single-agent palette command acts on the
selected card. That selection can remain when a filter hides the card or another editor tab has focus. A `run_id` that names
no running card does nothing; any other argument is refused with
`Expected { "run_id": "<run ID>" }.` (CMD-7). Stop Agent stops at once, with no confirmation
([AGENT-12](../workspace-agents.md)).

### Context keys

| Key | True when | Set by |
| --- | --- | --- |
| `facade.implementation` | `framework` once Facade Framework is ready for this window | `extension/vscode/src/host/service.ts` `activateFacade` |
| `facade.hasAgents` | The panel has a card to show | `extension/vscode/src/ui/panel.ts` `PanelView` |
| `facade.agentSelected` | A card is selected | The same |
| `facade.agentSelectedPinned` | The selected card's agent is pinned | The same |
| `facade.agentSelectedPinnable` | The selected card's agent can be pinned | The same |
| `facade.agentSelectedVisible` | The selected card is shown: no filter hides it | The same |
| `facade.agentSelectedCanMoveUp`, `facade.agentSelectedCanMoveDown` | The selected card can move that way among the shown cards | The same |
| `facade.facadeCommandMissing` | `facade` is not on the PATH the window's terminals start with, and Install has not put it there | `extension/vscode/src/host/framework/environment.ts` `FacadeCommand` |

The heading menu sets `webviewSection` to `project`, `projectKey` to the machine and main-folder key and
`webviewMoveUp` and `webviewMoveDown` according to the visible groups. It supplies no agent target.

A card's menu reads the page's own context: `webviewSection` is `agent` on a card, and `webviewMoveUp` and
`webviewMoveDown` say which way it can move. The page turns off the editor's own Cut, Copy and Paste items there.

### Open Settings and Edit in facade.json

Open Settings shows the extension's section of VS Code's Settings (query `@ext:` and the extension's ID), through
`workbench.action.openSettings2` in a local window and `workbench.action.openRemoteSettings` in a remote one, where
the machine settings are. A remote window with `workbench.settings.editor` set to `json` would show the remote
`settings.json` without the section, so there Open Settings runs Edit in facade.json. The Open Settings of an
unusable `facade.home`'s notification opens the same tab at that setting (`@id:facade.home`).

Edit in facade.json asks this window's Facade Framework for its status and opens the `settings_file` it names, the
`facade.json` of the window's Facade home ([SET-1](../../../framework/spec/interfaces/settings.md)); in a remote window,
the remote machine's. Where the file is still missing then, the command first asks that Facade Framework for this
machine's CLIs (`cli.list`), so that Facade Framework, reading its settings, writes its commented template
([SET-2](../../../framework/spec/interfaces/settings.md)); the command then opens the file. The extension writes no
file of its own, not even an empty `{}`. The file opens as a kept tab, not a preview.

| Failure | Sentence |
| --- | --- |
| Facade Framework cannot be asked | `Facade Code could not open facade.json: {0}. Fix the reported problem and try again.` A more specific recovery instruction from Framework takes precedence. |
| Its status names no absolute path | `Facade Code could not find the path to facade.json. Open the file manually from your Facade Code data folder.` |
| Its list of CLIs fails, or the editor cannot open the file | `Facade Code could not open "{0}": {1}. Fix the reported problem and try again.` The path is relative to `~` inside the home folder. A more specific recovery instruction takes precedence. |

### Settings

The `Facade Code` section in Settings lists Home, Stop Agents On Window Close, Agent List Style and Group Agents By Folder, in that order.

| Field | Value |
| --- | --- |
| ID and name | `facade.home`, shown as `Facade: Home` |
| Type and scope | A string, scope `machine`: only the machine's settings hold it, never a workspace's |
| Shown when unset | `~/.facade`, which does not override `FACADE_HOME` ([WIN-4](../window.md)) |
| Accepted | Empty; a path starting with `~/` or `~\`, or `/`; a drive such as `C:\` or `C:/`; a share such as `\\server\share` |
| Problem under the box | `Enter an absolute path or a path starting with ~/.` |
| Description | ``Folder for Facade Code settings and agent data. Leave blank to use `FACADE_HOME` if set, or `~/.facade` otherwise.`` |
| Second paragraph | `Configure YOLO mode, default agent names, and CLI launch options in [facade.json](command:facade.openSettingsFile).` |

| Window setting | Description | Choices in order |
| --- | --- | --- |
| Stop Agents On Window Close (WIN-21) | Choose which agents to stop when you close or reload this window, switch workspaces, or restart extensions. | Stop workspace agents and all their descendants, Stop workspace agents only, Stop agents matching the Auto filter, Keep all agents running |
| Agent List Style (VIEW-11) | Show each agent’s summary next to its name or on the line below. | Single-line list, Two-line cards |
| Group Agents By Folder (VIEW-41) | Group agents by folder. Agents in linked worktrees appear under the repository’s main folder. | Checked by default |

See [WIN-4 to WIN-8](../window.md) for how a home path is resolved. Agent launch settings are in
`facade.json`, which Facade Framework reads ([settings](../../../framework/spec/interfaces/settings.md)): YOLO, the
names for new agents and how each CLI starts. Its waits are Facade Framework's own
([OVR-8](../../../framework/spec/overview.md)), and no setting changes them.

### The facade.json schema

The source manifest's `jsonValidation` gives `**/facade.json` the English schema `media/settings.schema.json`, so the editor checks
the file, completes its fields and explains them on hover wherever the Facade home is, local or remote. It accepts
comments and trailing commas, and allows exactly the top-level settings `$schema`, `yolo`, `names` and `clis`. Under
`clis`, each built-in CLI's key gets that CLI's fields, and any other key is an added CLI that needs a `type`, one of
the built-ins or `custom`, with that type's fields. The schema includes Kimi Code (`kimi`) for Framework 0.1.2.
Its built-in entry and any added entry of type `kimi` accept `model` and reject `effort`. With Framework 0.1.1,
New Agent does not list Kimi Code as a built-in CLI. Entries of Qwen Code (`qwen`) have the same fields. New Agent
lists Qwen Code only with a Facade Framework that has it. `icon` takes a built-in's ID or one of the 16 robots:
`facade-red`, `facade-orange`, `facade-amber`, `facade-lime`, `facade-green`, `facade-teal`, `facade-sky`,
`facade-blue`, `facade-violet`, `facade-pink`, `facade-aurora`, `facade-sunset`, `facade-ocean`, `facade-orchid`,
`facade-pearl` and `facade-graphite`. `ci/inventory_extension.py` checks that its top-level keys and entry fields are
the ones Facade Framework reads.

### Commands between the two parts

| Command | What the Window Component answers | Rule |
| --- | --- | --- |
| `facade.window.identity` | The window's identity: a token kept across reloads, the editor session, the component's version and, in a Remote-SSH window, its remote authority; or that its record is damaged or unreadable | [WIN-32](../window.md) |
| `facade.window.terminalOwner` | The window's token and session, for a terminal's registration | [WIN-35](../window.md) |
| `facade.window.legacyInstance` | The 0.1.5 window instance of a window that had one, for its Pins | [DATA-9](storage.md) |
| `facade.window.terminals` | A terminal registration: `activate`, `retire`, `begin`, `finish` or `cancel`; true where it was taken | [WIN-35](../window.md), [WIN-34](../window.md) |

Each takes the caller's editor session ID (`vscode.env.sessionId`) and answers nothing for any other, so that a
window's earlier extension host, or another window's, gets no answer. They are no public API.

### Test commands

| Command | What it does |
| --- | --- |
| `facade.state` | Returns the panel's state |
| `facade.selectRow` | Selects the card `{ run_id }` names |
| `facade.openAgent` | Opens the terminal of the agent `{ run_id }` names and selects its card, as a click does; true where it opened |
| `facade.probe` | Asks the shown page about its elements |

They are registered only where the build defines `FACADE_TEST_MODE` as true, which `extension/vscode/scripts/build-it.mjs`
alone does; the page's probe is compiled out of the shipped page too.

### Scenarios

- You open the panel before Facade Framework is ready. The title bar shows no button, and the Command Palette offers
  Open Settings alone; the rest appear as soon as it is ready.
- You select a card and press Shift+F10, or click its gear. The menu includes Rename Agent..., Move Up or Move Down
  when the card can move in that direction, and Stop Agent. Stop Agent stops that card's agent immediately.
- You select a card, then run Pin Agent from the Command Palette while your focus is in a terminal. The selected
  card's agent is pinned.
- You bind a key to `facade.stopAgent` with the argument `{ "run_id": "<machine ID>/a3" }`. The key stops that agent
  wherever the focus is; once it has ended, the key does nothing.
- In a Remote-SSH window you choose Open Settings. The Settings editor opens on the Remote tab at Facade Extension's
  section; with `workbench.settings.editor` set to `json`, the remote `facade.json` opens instead.
- You choose Edit in facade.json in a new Facade home. The file opens as Facade Framework wrote it
  ([SET-2](../../../framework/spec/interfaces/settings.md)).
- `facade` is not on your terminals' PATH. Install 'facade' Command in PATH... is in the `…` menu; once it succeeds, the
  entry leaves the menu.

### Why it works this way

- **One command, one title, everywhere.** A person who learns a name in a menu finds the same name in the palette and
  in a key binding's list ([EXT-12](../overview.md)).
- **The palette acts on the selected card** because the focus is often in a terminal when a command is run; a card's
  menu identifies its own card so that each menu action targets that agent.
- **Only Open Settings before Facade Framework is ready**: the others need Facade Framework, and a New Agent...
  offered before it is ready could only wait for it or fail; Open Settings is what a person needs to fix a setting.
- **No key bindings**: any key the extension took could take a key the person or another extension uses; VS Code's
  Keyboard Shortcuts lets each person choose.
- **One setting.** CLIs, YOLO and names live in `facade.json`, which Shell and the MCP entry point read too; a second
  place in VS Code would disagree with the first.

### Not done

- No command to delete an agent, a worktree or a folder, to make a worktree, or to copy a reference
  ([overview](../overview.md), [EXT-17](../overview.md), [EXT-18](../overview.md)).
- No command for messages or a next agent needing attention ([EXT-8](../overview.md), [EXT-19](../overview.md)).
- No key binding, keyboard shortcut or chord of the extension's own.
- No setting but `facade.home`: no CLI, model, wait, tools, default CLI or worktree setting.
- No public API for other extensions: the Window Component's commands and the test commands are not one.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| CMD-1 | THE manifest MUST contribute exactly the twenty commands of the commands table, each with one `facade.` ID, its title and the category `Facade Code`, AND every surface that names a command MUST use its title. | `extension/vscode/package.json` `contributes.commands`; `extension/l10n/package.nls.json`; `extension/vscode/src/ui/catalog.ts` `COMMANDS`; `extension/vscode/src/ui/presentation.ts` `openSettingsLabel`, `editSettingsFileLabel` | `extension/vscode/src/test/catalog.test.ts` `every command has one catalog ID and its title in the Facade Code category…`, `the Facade Framework panel registers exactly its UI commands from the manifest…`; `extension/vscode/src/test/l10n.test.ts` `a command's title is the same words in the palette, its pickers, buttons and the settings that name it…` | implemented |
| CMD-2 | THE view's title bar MUST show Filter Agents..., Resume Agent... and New Agent... in that order, all three only WHILE Facade Framework is ready. | `extension/vscode/package.json` `menus.view/title` | `extension/vscode/src/test/catalog.test.ts` `menus and their conditions are…` | implemented |
| CMD-3 | THE view's `…` menu MUST hold Install 'facade' Command in PATH... WHILE `facade.facadeCommandMissing` is true, Manage Machines... WHILE Facade Framework is ready, AND after a separator Open Settings always. | `extension/vscode/package.json` `menus.view/title` | `extension/vscode/src/test/catalog.test.ts` `…menu is Install 'facade' Command in PATH... while offered…`, `menus and their conditions are…` | implemented |
| CMD-4 | WHEN a card menu opens, THE extension MUST offer Show Agent Details in the single-line list, then Pin or Unpin where applicable, then Rename Agent..., available moves and Stop Agent. The card menu MUST NOT offer either Here command. A folder menu MUST group New Agent Here... before Resume Agent Here..., followed by available moves and Stop All in This Group. Pinned MUST offer Stop and Unpin All alone. The Here commands MUST use the supplied folder or run only. | `extension/vscode/package.json` `menus.webview/context`; `extension/vscode/src/webview/panel.ts` `contextOf` | `extension/vscode/src/test/catalog.test.ts` `menus and their conditions are…`; `extension/vscode/src/test/commands.test.ts` `…a card's menu names its exact run…` | implemented |
| CMD-5 | THE Command Palette MUST offer each command under its condition in the commands table, AND MUST NOT offer Edit in facade.json or the menu-only commands. | `extension/vscode/package.json` `menus.commandPalette` | `extension/vscode/src/test/catalog.test.ts` `menus and their conditions are…` | implemented |
| CMD-6 | WHILE Facade Framework is not ready for the window, THE extension MUST offer only Open Settings, AND MUST set `facade.implementation` to `framework` once it is; IF its start failed, THEN every command MUST show the startup failure's notification again (WIN-18). | `extension/vscode/src/host/service.ts` `activateFacade`, `sayActivationFailed` | `extension/vscode/src/test/host.activation.test.ts` `a window whose Facade Extension could not start: each of its commands says why…` | implemented |
| CMD-7 | WHEN a single-agent command available in the palette runs, THE extension MUST act on the card that `{ "run_id" }` names, ELSE on the selected card; IF that card is no longer there, THEN it MUST do nothing; IF the argument is not `{ "run_id": <string> }`, THEN it MUST refuse it with `invalid_argument`; it MUST NOT act on another card. | `extension/vscode/src/ui/commands/agent.ts` `targetOf`; `extension/vscode/src/ui/commands/panel.ts` `registerPanelUi` | `extension/vscode/src/test/commands.test.ts` `…a card's menu names its exact run, including same-numbered agents on two machines…` | implemented |
| CMD-8 | THE manifest MUST NOT contribute key bindings. | `extension/vscode/package.json` `contributes` | `extension/vscode/src/test/catalog.test.ts` `one view container and webview, startup activation, native New Agent and CLI icons…` | implemented |
| CMD-9 | WHEN the panel's state changes, THE extension MUST set each context key of the context keys table that changed, AND only those. | `extension/vscode/src/ui/panel.ts` `PanelView.sayContext`; `extension/vscode/src/host/framework/environment.ts` `FacadeCommand`; `extension/vscode/src/ui/catalog.ts` `CONTEXT` | `extension/vscode/src/test/panel.view.test.ts` `…the badge counts the shown cards whose dot is yellow or red…` | implemented |
| CMD-10 | WHEN the person runs Open Settings, THE extension MUST open VS Code's Settings at its section with `workbench.action.openSettings2` in a local window AND `workbench.action.openRemoteSettings` in a remote one; WHERE the window is remote AND `workbench.settings.editor` is `json`, IT MUST run Edit in facade.json instead. | `extension/vscode/src/host/framework/settings.ts` `openSettingsOf`, `openFacadeSettings` | `extension/vscode/src/test/host.activation.test.ts` `Open Settings opens Facade Extension's section on the User tab, or the Remote tab in a remote window…`, `in a remote window, Open Settings opens the Remote tab of the editor's Settings…` | implemented |
| CMD-11 | WHEN the person runs Edit in facade.json, THE extension MUST ask Facade Framework's `daemon.status` for `settings_file` AND open that file in an editor tab that is not a preview. | `extension/vscode/src/host/framework/settings.ts` `frameworkSettings` | `extension/vscode/src/test/frameworkConnection.test.ts` `…Edit in facade.json uses the live status path and asks Framework to create only a missing file`; `extension/vscode/src/test/configuration.test.ts` `…editing a missing settings file uses Framework’s commented template and preserves saved edits` | implemented |
| CMD-12 | IF the file `daemon.status` names is missing, THEN Edit in facade.json MUST first call Facade Framework's `cli.list` for this machine, so that Facade Framework writes its template (SET-2), AND then open the file; THE extension MUST NOT write the file itself; IF a step fails, THEN IT MUST show the failure's sentence of the failures table AND open nothing. | `extension/vscode/src/host/framework/settings.ts` `frameworkSettings`; `extension/vscode/src/host/framework/index.ts` `activateFramework` (`listClis`) | `extension/vscode/src/test/configuration.test.ts` `…editing a missing settings file uses Framework’s commented template and preserves saved edits`, `…a failed Framework read reports the error without creating an empty settings file`; `extension/vscode/src/test/frameworkConnection.test.ts` `…Edit in facade.json uses the live status path and asks Framework to create only a missing file` | implemented |
| CMD-13 | THE manifest MUST contribute `facade.home` as a `machine` string, shown `~/.facade`, accepting an empty value, `~/`, `~\`, `/`, a drive or a share, with its problem and description as the settings table gives them. It MUST also provide the window checkbox `facade.groupAgentsByFolder`, initially checked, after Agent List Style. | `extension/vscode/package.json` `contributes.configuration`; `extension/l10n/package.nls.json` `config.home`, `config.home.pattern` | `extension/vscode/src/test/catalog.test.ts` `settings retain Facade Home, link to facade.json, and keep its schema…` | implemented |
| CMD-14 | THE manifest MUST associate `**/facade.json` with the editor language’s copy of `media/settings.schema.json`, with English as the fallback (DEV-18). Only the user-facing text MAY differ. Every copy MUST accept what Facade Framework's reader accepts and refuse what it refuses: its top-level settings, entry fields, types, icons and the names of added CLIs (SET-4, SET-7, SET-8). | `extension/vscode/package.json` `contributes.jsonValidation`; `extension/vscode/media/settings.schema.json` `properties.clis.propertyNames`, `definitions`; `ci/inventory_extension.py` `_settings` checks the settings and fields | `extension/vscode/src/test/catalog.test.ts` `settings retain Facade Home, link to facade.json, and keep its schema…`, `the settings schema covers the CLI icons and reserves built-in names…`, `Kimi Code entries accept a model but no reasoning effort…`, `Qwen Code entries accept a model but no reasoning effort…`; `extension/vscode/src/test/integration/run.ts` checks the schema against `cli.list` | implemented |
| CMD-15 | THE Window Component MUST register `facade.window.identity`, `facade.window.terminalOwner`, `facade.window.legacyInstance` and `facade.window.terminals` without contributing them, AND each MUST answer nothing for a session ID other than its own editor session's. | `extension/vscode/src/base/windowIdentity.ts` `WINDOW_IDENTITY_COMMAND`, `WINDOW_TERMINAL_OWNER_COMMAND`, `WINDOW_LEGACY_INSTANCE_COMMAND`, `WINDOW_TERMINALS_COMMAND`; `extension/vscode/src/host/window.ts` `activate`; `extension/vscode/src/host/windowTerminals.ts` `WindowTerminals.request` | `extension/vscode/src/test/host.activation.test.ts` `the identity command answers the current session with the persisted window token and component version, refuses stale sessions…` | implemented |
| CMD-16 | WHERE the build defines `FACADE_TEST_MODE` as true, THE extension MUST register `facade.state`, `facade.selectRow`, `facade.openAgent` and `facade.probe`; THE shipped build AND every manifest MUST hold none of them. | `extension/vscode/src/ui/catalog.ts` `TEST_COMMANDS`; `extension/vscode/src/ui/commands/panel.ts` `registerTestUi`; `extension/vscode/scripts/build-it.mjs` | `extension/vscode/src/test/catalog.test.ts` `the integration build adds only state, selectRow, openAgent and probe, which no manifest lists…`; `extension/vscode/scripts/package.test.mjs` `production manifest and executable bundles include Stop and exclude integration commands and the CLI fixture…` | implemented |

### Invariants

- The manifest's commands, `COMMANDS` in `extension/vscode/src/ui/catalog.ts` and the commands the panel and the host
  register are the same twenty.
- Every command title has one English text in `extension/l10n/package.nls.json` and one in each language.
- A command on one agent never acts on a card other than the one its argument or the selection names.
- The settings are `facade.home`, `facade.stopAgentsOnWindowClose`, `facade.agentListStyle` and `facade.groupAgentsByFolder`. `facade.json` configures Framework.
- No test command reaches a shipped package.

### Change guide

| To change | Touch | Run | Update |
| --- | --- | --- | --- |
| A command, its title or where it is offered | `extension/vscode/package.json` `contributes`; `extension/l10n/package.nls.json`; `extension/vscode/src/ui/catalog.ts`; its registration in `extension/vscode/src/ui/commands/` or the host | `npm run compile`, `npm test` (`catalog.test.ts`, `commands.test.ts`), `node scripts/l10n.mjs check`; `python3 -B ci/acceptance.py catalog` from the repository's root | This file; `ci/inventory_extension.py` reads the manifest |
| A context key | `extension/vscode/src/ui/catalog.ts` `CONTEXT`; `extension/vscode/src/ui/panel.ts` `PanelView.sayContext`; the `when` clauses | `npm test` (`panel.view.test.ts`, `catalog.test.ts`) | The context keys table |
| Open Settings or Edit in facade.json | `extension/vscode/src/host/framework/settings.ts` | `npm test` (`configuration.test.ts`, `frameworkConnection.test.ts`, `host.activation.test.ts`) | CMD-10 to CMD-12 |
| `facade.home` | `extension/vscode/package.json` `contributes.configuration`; `extension/l10n/package.nls.*.json` | `npm test` (`catalog.test.ts`), `node scripts/l10n.mjs check` | CMD-13; WIN-4 for what it does |
| The schema | `extension/vscode/media/settings.schema.json`, after Facade Framework's reader | `python3 -B ci/acceptance.py catalog` | CMD-14 |
| A Window Component command | `extension/vscode/src/base/windowIdentity.ts`; `extension/vscode/src/host/window.ts` | `npm test` (`host.activation.test.ts`, `windowTerminals.test.ts`) | CMD-15; both parts ship together (DEV-9) |

Run the npm and `scripts` commands from `extension/vscode/`.

### Pitfalls

- `facade.openSettings` has no `commandPalette` entry: that is what keeps it in the Command Palette while the window
  starts (CMD-6). Adding one with a `when` hides it there until it holds. New Agent... waits for Facade Framework in
  the title bar and the Command Palette, like Resume Agent... and Filter Agents... (CMD-2, CMD-6).
- A command contributed but registered nowhere makes the editor say it has no such command. The startup failure
  registers every `COMMANDS` ID itself for that reason (`extension/vscode/src/host/service.ts` `sayActivationFailed`).
- Edit in facade.json and Install 'facade' Command in PATH... are registered by the host, not the panel
  (`extension/vscode/src/host/framework/index.ts` `activateFramework`); the catalog test counts them apart.
- The schema's name rule lists Facade Framework's built-in IDs and names
  ([SET-8](../../../framework/spec/interfaces/settings.md)): a new built-in changes it too, and the catalog test checks
  both. Its `$comment` names Facade Framework's [settings](../../../framework/spec/interfaces/settings.md), which say
  what the file means.
- `run_id` is an agent's key, `{machine_id}/{agent_id}`, not a run's ID ([glossary](../../glossary.md)): the name
  stays because key bindings may carry it.

### Inconsistencies and open questions

1. **`facade.hasAgents` is set but read by nothing.** No `when` clause in the manifest uses it. Options: drop it;
   keep it for people's own key bindings.
2. **Rules without a test of their own:** CMD-15's other three commands, of which
   only `facade.window.identity` is tested here (`windowTerminals.test.ts` covers the registrations, WIN-35).
