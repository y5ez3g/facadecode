# VS Code commands and settings

Use CMD to find an action, its targets, arguments or enablement. For the action’s behavior, follow the
[VS Code rule index](../../README.md#rule-ids).

People bind keys to these IDs and pass arguments from their settings. Treat IDs, titles and
arguments as a published contract (DEV-9).

## Rules

### The catalog

| ID | Rule |
| --- | --- |
| CMD-1 | THE manifest MUST contribute exactly the twenty commands of the commands table, each with one `facade.` ID, its title and the category `Facade Code`, AND every surface that names a command MUST use its title. |
| CMD-2 | THE view's title bar MUST show Filter Agents..., Resume Agent... and New Agent... in that order, all three only WHILE Facade Framework is ready. |
| CMD-3 | THE view's `…` menu MUST hold Install 'facade' Command in PATH... WHILE `facade.facadeCommandMissing` is true, Manage Machines... WHILE Facade Framework is ready, AND after a separator Open Settings always. |
| CMD-4 | WHEN a card menu opens, THE extension MUST offer Show Agent Details in the single-line list, then Pin or Unpin where applicable, then Rename Agent..., available moves and Stop Agent. The card menu MUST NOT offer either Here command. A folder menu MUST group New Agent Here... before Resume Agent Here..., followed by available moves and Stop All in This Group. Pinned MUST offer Stop and Unpin All alone. The Here commands MUST use the supplied folder or run only. |
| CMD-5 | THE Command Palette MUST offer each command under its condition in the commands table, AND MUST NOT offer Edit in facade.json or the menu-only commands. |
| CMD-6 | WHILE Facade Framework is not ready for the window, THE extension MUST offer only Open Settings, AND MUST set `facade.implementation` to `framework` once it is; IF its start failed, THEN every command MUST show the startup failure's notification again (WIN-18). |

### Targets and context

| ID | Rule |
| --- | --- |
| CMD-7 | WHEN a single-agent command available in the palette runs, THE extension MUST act on the card that `{ "run_id" }` names, ELSE on the selected card; IF that card is no longer there, THEN it MUST do nothing; IF the argument is not `{ "run_id": <string> }`, THEN it MUST refuse it with `invalid_argument`; it MUST NOT act on another card. |
| CMD-8 | THE manifest MUST NOT contribute key bindings. |
| CMD-9 | WHEN the panel's state changes, THE extension MUST set each context key of the context keys table that changed, AND only those. |

### Settings

| ID | Rule |
| --- | --- |
| CMD-10 | WHEN the person runs Open Settings, THE extension MUST open VS Code's Settings at its section with `workbench.action.openSettings2` in a local window AND `workbench.action.openRemoteSettings` in a remote one; WHERE the window is remote AND `workbench.settings.editor` is `json`, IT MUST run Edit in facade.json instead. |
| CMD-11 | WHEN the person runs Edit in facade.json, THE extension MUST ask Facade Framework's `daemon.status` for `settings_file` AND open that file in an editor tab that is not a preview. |
| CMD-12 | IF the file `daemon.status` names is missing, THEN Edit in facade.json MUST first call Facade Framework's `cli.list` for this machine, so that Facade Framework writes its template (SET-2), AND then open the file; THE extension MUST NOT write the file itself; IF a step fails, THEN IT MUST show the failure's sentence of the failures table AND open nothing. |
| CMD-13 | THE manifest MUST contribute `facade.home` as a `machine` string, shown `~/.facade`, accepting an empty value, `~/`, `~\`, `/`, a drive or a share, with its problem and description as the settings table gives them. It MUST also provide the window checkbox `facade.groupAgentsByFolder`, initially checked, after Agent List Style. |
| CMD-14 | THE manifest MUST associate `**/facade.json` with the editor language’s copy of `media/settings.schema.json`, with English as the fallback (DEV-18). Only the user-facing text MAY differ. Every copy MUST accept what Facade Framework's reader accepts and refuse what it refuses: its top-level settings, entry fields, types, icons and the names of added CLIs (SET-4, SET-7, SET-8). |

### Internal and test commands

| ID | Rule |
| --- | --- |
| CMD-15 | THE Window Component MUST register `facade.window.identity`, `facade.window.terminalOwner`, `facade.window.legacyInstance` and `facade.window.terminals` without contributing them, AND each MUST answer nothing for a session ID other than its own editor session's. |
| CMD-16 | WHERE the build defines `FACADE_TEST_MODE` as true, THE extension MUST register `facade.state`, `facade.selectRow`, `facade.openAgent` and `facade.probe`; THE shipped build AND every manifest MUST hold none of them. |

## The commands

"Ready" is Facade Framework ready for this window: the context key `facade.implementation` is `framework` (CMD-6).

| Title | ID | Title bar | `…` menu | Card | Command Palette | Behavior |
| --- | --- | --- | --- | --- | --- | --- |
| New Agent... | `facade.newAgent` | Ready, icon `$(facade-new-agent)` | - | - | Ready | PICK-15 |
| Resume Agent... | `facade.resumeAgent` | Ready, icon `$(history)` | - | - | Ready | PICK-30 |
| Filter Agents... | `facade.filter` | Ready, icon `$(list-filter)` | - | - | Ready | PICK-1 |
| Go to Agent... | `facade.goToAgent` | - | - | - | Ready | PICK-41 |
| Rename Agent... | `facade.renameAgent` | - | - | Menu | A card is selected | AGENT-10 |
| Stop Agent | `facade.stopAgent` | - | - | Menu | A card is selected | AGENT-12 |
| Pin Agent | `facade.pinAgent` | - | - | - | The selected card can be pinned and is not | AGENT-17 |
| Unpin Agent | `facade.unpinAgent` | - | - | - | The selected card is pinned | AGENT-17 |
| Show Agent Details | `facade.showAgentDetails` | - | - | - | The selected card is shown | VIEW-37 |
| Move Up | `facade.moveUp` | - | - | Menu, where it can move up | The selected card can move up | VIEW-42 |
| Move Down | `facade.moveDown` | - | - | Menu, where it can move down | The selected card can move down | VIEW-42 |
| Manage Machines... | `facade.manageMachines` | - | Ready | - | Ready | PICK-47 |
| Install 'facade' Command in PATH... | `facade.installCommand` | - | While offered | - | While offered | TAB-42 |
| Open Settings | `facade.openSettings` | - | Always | - | Always | CMD-10 |
| Edit in facade.json | `facade.openSettingsFile` | - | - | - | Never | CMD-11 |
| Move Up | `facade.moveProjectUp` | - | - | Folder heading with a preceding group | Never | VIEW-42 |
| Move Down | `facade.moveProjectDown` | - | - | Folder heading with a following group | Never | VIEW-42 |
| New Agent Here... | `facade.newAgentHere` | - | - | Folder heading | Never | PICK-58 |
| Resume Agent Here... | `facade.resumeAgentHere` | - | - | Folder heading | Never | PICK-59 |
| Stop All in This Group | `facade.stopProjectAgents` | - | - | Folder heading | Never | VIEW-44 |
| Stop and Unpin All | `facade.stopPinnedAgents` | - | - | Pinned heading | Never | VIEW-44 |

The same actions have other ways in, which do not run these commands but do what they do:

| Action | Also from |
| --- | --- |
| New Agent... | The panel's empty states (VIEW-7) |
| Resume Agent... | The empty panel (VIEW-7) |
| Rename Agent... | F2 on the panel's card (VIEW-54) |
| Pin Agent, Unpin Agent | The card's menu (VIEW-21) |
| Show Agent Details | The card's ⓘ (VIEW-32) |
| Open Settings | New Agent's `Open Settings` row (PICK-20); the notification of an unusable `facade.home` opens the same tab at that setting (WIN-6) |
| Edit in facade.json | The link in `facade.home`'s description; an error notification the settings file caused (EXT-11); the warning New Agent shows for a problem of the settings file (PICK-20) |

Each menu groups its items as the editor draws groups, with a line between groups:

| Menu | Groups, in order |
| --- | --- |
| Title bar | Filter Agents..., Resume Agent..., New Agent... |
| `…` | Install 'facade' Command in PATH..., Manage Machines...; then Open Settings |
| Single-line list | Show Agent Details, Pin Agent or Unpin Agent when applicable, Rename Agent..., then available moves and Stop Agent |
| Two-line cards | Pin Agent or Unpin Agent when applicable, Rename Agent..., then available moves and Stop Agent |
| Folder heading | New Agent Here..., Resume Agent Here..., available moves, then Stop All in This Group |
| Pinned heading | Stop and Unpin All |

## Targets

New Agent Here... and Resume Agent Here... take the folder heading's `projectKey`. Existing key bindings can
also pass a live `run_id` to target that agent's exact working folder on its machine.
A missing or expired target and the Pinned heading do nothing. Neither command uses the current selection.

A card's menu gives its command the card it was opened on, as `{ "run_id": "<machine ID>/<agent number>" }`. The same
argument works from a key binding of the person's own. Without an argument, a single-agent palette command acts on the
selected card. That selection can remain when a filter hides the card or another editor tab has focus. A `run_id` that names
no running card does nothing; any other argument is refused with
`Expected { "run_id": "<run ID>" }.` (CMD-7). Stop Agent stops at once, with no confirmation
(AGENT-12).

## Context keys

| Key | True when |
| --- | --- |
| `facade.implementation` | `framework` once Facade Framework is ready for this window |
| `facade.hasAgents` | The panel has a card to show |
| `facade.agentSelected` | A card is selected |
| `facade.agentSelectedPinned` | The selected card's agent is pinned |
| `facade.agentSelectedPinnable` | The selected card's agent can be pinned |
| `facade.agentSelectedVisible` | The selected card is shown: no filter hides it |
| `facade.agentSelectedCanMoveUp`, `facade.agentSelectedCanMoveDown` | The selected card can move that way among the shown cards |
| `facade.facadeCommandMissing` | `facade` is not on the PATH the window's terminals start with, and Install has not put it there |

The heading menu sets `webviewSection` to `project`, `projectKey` to the machine and main-folder key and
`webviewMoveUp` and `webviewMoveDown` according to the visible groups. It supplies no agent target.

A card's menu reads the page's own context: `webviewSection` is `agent` on a card, and `webviewMoveUp` and
`webviewMoveDown` say which way it can move. The page turns off the editor's own Cut, Copy and Paste items there.

## Open Settings and Edit in facade.json

In a remote window with the JSON settings editor, opening the remote `settings.json`
cannot select the extension's section. This is why CMD-10 opens `facade.json` instead.
The recovery action for an invalid `facade.home` still targets that setting (WIN-6).
Use the following failure messages for CMD-12.

| Failure | Sentence |
| --- | --- |
| Facade Framework cannot be asked | `Facade Code could not open facade.json: {0}. Fix the reported problem and try again.` A more specific recovery instruction from Framework takes precedence. |
| Its status names no absolute path | `Facade Code could not find the path to facade.json. Open the file manually from your Facade Code data folder.` |
| Its list of CLIs fails, or the editor cannot open the file | `Facade Code could not open "{0}": {1}. Fix the reported problem and try again.` The path is relative to `~` inside the home folder. A more specific recovery instruction takes precedence. |

## Settings

The `Facade Code` section in Settings lists Home, Stop Agents On Window Close, Agent List Style and Group Agents By Folder, in that order.

| Field | Value |
| --- | --- |
| ID and name | `facade.home`, shown as `Facade: Home` |
| Type and scope | A string, scope `machine`: only the machine's settings hold it, never a workspace's |
| Shown when unset | `~/.facade`, which does not override `FACADE_HOME` (WIN-4) |
| Accepted | Empty; a path starting with `~/` or `~\`, or `/`; a drive such as `C:\` or `C:/`; a share such as `\\server\share` |
| Problem under the box | `Enter an absolute path or a path starting with ~/.` |
| Description | ``Folder for Facade Code settings and agent data. Leave blank to use `FACADE_HOME` if set, or `~/.facade` otherwise.`` |
| Second paragraph | `Configure YOLO mode, default agent names, and CLI launch options in [facade.json](command:facade.openSettingsFile).` |

| Window setting | Description | Choices in order |
| --- | --- | --- |
| Stop Agents On Window Close (WIN-21) | Choose which agents to stop when you close or reload this window, switch workspaces, or restart extensions. | Stop workspace agents and all their descendants, Stop workspace agents only, Stop agents matching the Auto filter, Keep all agents running |
| Agent List Style (VIEW-11) | Show each agent’s summary next to its name or on the line below. | Single-line list, Two-line cards |
| Group Agents By Folder (VIEW-41) | Group agents by folder. Agents in linked worktrees appear under the repository’s main folder. | Checked by default |

See WIN-4 to WIN-8 for how a home path is resolved. Agent launch settings are in
`facade.json`, which Facade Framework reads ([settings](../../../framework/spec/interfaces/settings.md)): YOLO, the
names for new agents and how each CLI starts. Its waits are Facade Framework's own
(OVR-8), and no setting changes them.

## The facade.json schema

The source manifest's `jsonValidation` gives `**/facade.json` the English schema `media/settings.schema.json`, so the editor checks
the file, completes its fields and explains them on hover wherever the Facade home is, local or remote. It accepts
comments and trailing commas, and allows exactly the top-level settings `$schema`, `yolo`, `names` and `clis`. Under
`clis`, each built-in CLI's key gets that CLI's fields, and any other key is an added CLI that needs a `type`, one of
the built-ins or `custom`, with that type's fields. The schema includes Kimi Code (`kimi`) for Framework 0.1.2.
Kimi Code and Qwen Code entries accept `model` and reject `effort`. New Agent lists either CLI
only if the installed Framework offers it. Framework 0.1.1 omits Kimi Code. Keep built-in names and
icon choices in sync with the settings schema (`extension/vscode/media/`).

## Commands between the two parts

The two parts ship with the same version (DEV-9). In a remote window, the workspace extension and the local
Window Component update separately, so their versions can differ. Keep new fields optional. Ignore unfamiliar
fields in an otherwise valid request or reply. Reject terminal registrations with an unknown request kind,
missing required fields or invalid values.

| Command | What the Window Component answers | Rule |
| --- | --- | --- |
| `facade.window.identity` | The window's identity: a token kept across reloads, the editor session, the component's version and, in a Remote-SSH window, its remote authority; or that its record is damaged or unreadable | WIN-32 |
| `facade.window.terminalOwner` | The window's token and session, for a terminal's registration | WIN-35 |
| `facade.window.legacyInstance` | The 0.1.5 window instance of a window that had one, for its Pins | DATA-9 |
| `facade.window.terminals` | A terminal registration: `activate`, `retire`, `begin`, `finish` or `cancel`; true where it was taken | WIN-35, WIN-34 |

Each takes the caller's editor session ID (`vscode.env.sessionId`) and answers nothing for any other, so that a
window's earlier extension host, or another window's, gets no answer.

## Test commands

| Command | What it does |
| --- | --- |
| `facade.state` | Returns the panel's state |
| `facade.selectRow` | Selects the card `{ run_id }` names |
| `facade.openAgent` | Opens the terminal of the agent `{ run_id }` names and selects its card, as a click does; true where it opened |
| `facade.probe` | Asks the shown page about its elements |

They are registered only where the build defines `FACADE_TEST_MODE` as true, which `extension/vscode/scripts/build-it.mjs`
alone does; the page's probe is compiled out of the shipped page too.

## Why it works this way

- **One command, one title, everywhere.** A person who learns a name in a menu finds the same name in the palette and
  in a key binding's list (EXT-12).
- **The palette acts on the selected card** because the focus is often in a terminal when a command is run; a card's
  menu identifies its own card so that each menu action targets that agent.
- **Only Open Settings before Facade Framework is ready**: the others need Facade Framework, and a New Agent...
  offered before it is ready could only wait for it or fail; Open Settings is what a person needs to fix a setting.
- **No key bindings**: any key the extension took could take a key the person or another extension uses; VS Code's
  Keyboard Shortcuts lets each person choose.
- **Shared settings.** Shell and MCP also read `facade.json`. A second source for CLIs,
  YOLO or agent names in VS Code could give the same agent conflicting settings.
- Window Component and test commands provide no public API for other extensions.

When changing a command, its title or where it appears, check the
CI inventory (`ci/inventory_extension.py`). It reads the manifest.

## Pitfalls

- `facade.openSettings` has no `commandPalette` entry: that is what keeps it in the Command Palette while the window
  starts (CMD-6). Adding one with a `when` hides it there until it holds. New Agent... waits for Facade Framework in
  the title bar and the Command Palette, like Resume Agent... and Filter Agents... (CMD-2, CMD-6).
- Register every contributed command even when startup fails. Otherwise the editor reports an
  unknown command. The host registers the settings-file and PATH actions independently of the panel.
- The schema's name rule lists Facade Framework's built-in IDs and names
  (SET-8): a new built-in changes it too, and the catalog test checks
  both.
- Despite its name, `run_id` holds the agent key `{machine_id}/{agent_id}`. Keep the name for existing key bindings.

## Inconsistencies and open questions

1. **`facade.hasAgents` is set but read by nothing.** No `when` clause in the manifest uses it. Options: drop it;
   keep it for people's own key bindings.
