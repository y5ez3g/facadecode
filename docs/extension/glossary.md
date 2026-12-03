# Glossary

One meaning, one word. Facade Extension's code, documentation, test names, logs and the words a person sees use the
words below. Facade Framework's [glossary](../framework/glossary.md) defines the words the two products share: a row
here that says "as Facade Framework" keeps that meaning and links it, and this glossary adds only the editor's own.
Command titles are in [commands](spec/interfaces/commands.md); the rules for words a person sees are
[EXT-12 to EXT-14](spec/overview.md#words).

Each table gives the word to use, what it means, and the words not to use for that meaning. A word in "Not these" may
still have a meaning of its own elsewhere in this glossary. [Names not yet changed](#names-not-yet-changed) lists the
names in the code that still differ; a change that touches one renames it.

## Products and parts

| Use | Means | Not these |
| --- | --- | --- |
| Facade Code | The umbrella name people see. Its sub-products are Facade Framework, Facade Extension and Facade IDE. UI and public texts name a sub-product only where the reader needs to know which part (a version, an update, a reinstall); otherwise they say Facade Code. Developer documents and code use the sub-products' names | Facade Extension or Facade Framework, in a text a person sees where the part does not matter |
| Facade Extension | The VS Code extension: VS Code's entry point to Facade Framework, in two parts, the workspace extension and the Window Component. It runs no CLI itself. As [Facade Framework](../framework/glossary.md#product-and-entry-points) | the extension (in a person's words), Facade (alone) |
| workspace extension | The part of Facade Extension that runs in the window's workspace extension host, on this machine or a remote one: the panel, the pickers, the agent tabs and the connection to Facade Framework | execution component, runtime component |
| Window Component | The part `facadecode-window` that runs where the window is, even for a remote window: it gives the window its identity and closes stale agent tabs. Its store name is Facade Code Window Component | window extension, local component |
| Facade Framework, VS Code, Shell, MCP entry point | As [Facade Framework](../framework/glossary.md#product-and-entry-points) | Framework (alone, for the product), Orchestrator |
| machine | As [Facade Framework](../framework/glossary.md#machines-and-connections): one Facade home and its Facade Framework | node, host (for this) |
| this machine | The machine of the window's workspace extension host, a remote one in a remote window. Pickers write it `{name} · Local`, or `This machine · Local` where it has no name | local machine, host |

## The panel

| Use | Means | Not these |
| --- | --- | --- |
| panel | The extension's view, `facade.agents`, in its own activity-bar container `Facade Code` | sidebar, list, tree |
| page | The panel's webview document, made anew each time the view shows | webview (for the document), HTML |
| page generation | One page, named by the random ID it makes as it loads: 16 random bytes in hex | page token |
| card | One running managed agent in the panel | row, item, tile |
| avatar | A card's round image: its icon | logo (for this) |
| icon | The image of an agent's entry on cards, tabs and picker rows: the entry's `icon` in the settings file, else its type's, a built-in CLI's logo or a robot | logo (for a robot) |
| robot | One of the 16 colored faces an icon can name, `facade-red` to `facade-graphite`; `facade-pearl` stands for a custom program. On a card its eyes follow the pointer | - |
| dot | The mark at a card's avatar: green, yellow, red or none | light, badge (for this) |
| second line | The line under a card's name: an error, `Reconnecting…`, what is required, `Starting…`, the last thing said, or the state | status line, subtitle |
| details | The session name or terminal title, reference, start time and location shown when you select the card's ⓘ | tooltip, hover |
| card menu | The native menu opened from a card's gear, with Shift+F10, or with the menu key | context menu (in a person's words), popover |
| badge | A count in a round label: the activity bar's count of shown cards whose dot is yellow or red, or a picker row's number of agents | - |
| empty state | What the panel shows while it has no card to show, with its buttons | - |
| failure page | The page in place of the cards when Facade Framework could not start | error view |

## Agents and their tabs

| Use | Means | Not these |
| --- | --- | --- |
| agent, managed agent, run, session | As [Facade Framework](../framework/glossary.md#agents-and-runs) | - |
| agent tab | The editor tab that shows an agent's terminal: an Attach of the agent | terminal (alone), editor |
| Attach | As [Facade Framework](../framework/glossary.md#windows-locations-and-folders); a person never sees the word | adopt, take over |
| hide | Close an agent's tab: the agent runs on and its card stays | close (for the agent), detach |
| name | An agent's label, which may repeat; Facade Framework names an agent that has none ([LIFE-9](../framework/spec/lifecycle.md)) | title (for this) |
| title | The terminal title the agent's CLI set, which the pickers show, and the details where Facade Framework gives no session name | session name |
| reference | An agent's copyable address, such as `a3@devbox`: Facade Framework's [agent reference](../framework/glossary.md#agent-and-message-addresses) | ID, handle |
| state | As [Facade Framework](../framework/glossary.md#states). A card says Starting, Working, Attention required, Error, Done, Idle, Unknown or Reconnecting… | status |
| Done | A card's word for an agent whose turn ended while the person did not see it: Facade Framework's just done (`just_done`), or its tab not in front | finished |
| Reconnecting… | A card's word for an agent whose machine cannot be reached now | offline, disconnected (on a card) |
| turn | The work after someone sets an agent working: the person's Enter, a message, `facade send`, the first prompt | - |
| result | As [Facade Framework](../framework/glossary.md#messages): a 🔔 notice from Facade; a card's second line shows its summary | - |
| Facade tools | An agent's CLI's Facade Framework [tools](../framework/glossary.md#states); a card says `Facade tools unavailable` or `Facade tools disconnected` | MCP (alone), collaboration |
| saved CLI session | A session a CLI saved itself that no agent used, which Resume Agent lists under `Saved CLI Sessions` | conversation |
| start, stop, resume, end | As [Facade Framework](../framework/glossary.md#starting-and-ending) | launch, terminate, restore, restart, finish |
| Pin | As [Facade Framework](../framework/glossary.md#windows-locations-and-folders): keep an agent on the workspace's list of agents to resume when it reopens. Unpin takes it off | favorite |
| pin mark | The editor's own pin on an agent tab, kept in step with the agent's Pin | Pin (for this), native pin |
| Pin restoration | When a window opens, the resume of the workspace's Pins that no running agent holds | restore (alone) |
| roster | The workspace's saved list of its agents and Pins, one file its windows share | member list |

## Filters and pickers

| Use | Means | Not these |
| --- | --- | --- |
| picker | A native Quick Pick the extension opens: Filter Agents, New Agent, Resume Agent, Go to Agent and Manage Machines | menu, dialog |
| filter | What the panel shows: All, Auto, or the checked locations | view, scope |
| All | The filter that shows every running agent on every reachable machine | All Agents |
| Auto | The default filter: the agents in the workspace's folders, those the workspace started or resumed and their descendants, and its pinned agents | This Workspace |
| location | As [Facade Framework](../framework/glossary.md#windows-locations-and-folders): a machine and folder, here a repository, a worktree or a folder | place, directory |
| repository | A location that is a Git repository's main folder (`main` on the wire) | main checkout, repo |
| worktree, folder, home folder | As Facade Framework; pickers write the home folder `~` | directory, dir |
| New Location | New Agent's step to a location not listed: a machine, a folder, and a branch for a new worktree | - |

## Windows, homes and settings

| Use | Means | Not these |
| --- | --- | --- |
| window | As [Facade Framework](../framework/glossary.md#windows-locations-and-folders): a VS Code window | - |
| workspace | The VS Code context whose windows share its agents and Pins. It remembers the agents started or resumed there, their descendants and its Pins; opening an agent adds nothing ([AGENT-2](spec/workspace-agents.md)), where Facade Framework's [workspace](../framework/glossary.md#windows-locations-and-folders) says opened or started | logical window, member window |
| Facade home, home folder | As [Facade Framework](../framework/glossary.md#settings) | root, base (for this) |
| `Facade Code: Home` | The setting `facade.home`: a window's Facade home, over `FACADE_HOME` and `~/.facade` | Home (alone) |
| extension folder | `extension/` in the Facade home: the extension's own files | - |
| settings file, settings, entry, problem | As [Facade Framework](../framework/glossary.md#settings): `facade.json` in the Facade home, what it holds, one of its `clis`, one thing wrong in it | configuration file, config |
| built-in CLI | A CLI Facade Framework knows by itself ([SET-6](../framework/spec/interfaces/settings.md)) | default CLI |
| custom program | An entry of type `custom`: a program of the person's own ([START-24](../framework/spec/startup.md)) | adapter |
| window identity | What the Window Component tells the workspace extension of its window: a token kept across reloads | window ID |
| stale agent tab | An agent tab that an earlier extension host of the same window left behind | orphan tab |
| startup failure | A window whose Facade Framework could not start: the failure page and one notification | - |
| legacy implementation | As [Facade Framework](../framework/glossary.md#windows-locations-and-folders): 0.1.5's TypeScript execution service, ptyd and its supervisor | ptyd (in a person's words) |
| upgrade from 0.1.5 | A workspace window's first activation of 0.1.6: it stops the workspace's legacy agents, resumes them in Facade Framework and keeps their Pins | cutover, migration (in a person's words) |

## VS Code's words

VS Code's own words keep their meaning in its surfaces.

| Use | Means | Not these |
| --- | --- | --- |
| notification | VS Code's toast, which the extension shows in one presentation ([EXT-10](spec/overview.md)). Facade Framework's "notification" is a JSON-RPC request without a response | toast, popup |
| dialog | VS Code's modal message, which waits for an answer | popup |
| Quick Pick, Input Box | VS Code's picker and its one-line text box | dropdown, prompt |
| Command Palette, title bar, `…` menu | VS Code's command list, the view's title bar and its More Actions menu | - |
| context key | A value VS Code's `when` clauses read, which the extension sets | - |
| Restricted Mode, virtual workspace | VS Code's modes for an untrusted folder and for files that are not on a disk | - |

## Names not yet changed

These names in the code still differ from this glossary. Each is renamed when a change touches it; a stored or wire
name stays.

| Use | Names in the code |
| --- | --- |
| agent, [structured identity](../framework/glossary.md#agent-and-message-addresses) | `RunId` (an agent's `{machine_id}/{agent_id}`), `RunFacts` (an agent's facts), `run`; the card menu's argument `run_id` stays |
| upgrade from 0.1.5 | `legacyCutover`, `migration` |
| roster, workspace | `orchestrator-workspace.json`, `orchestrator-legacy-pins.json`, `orchestrator-pin-restore.json`, `facade.orchestratorEmptyWorkspaceKey`: stored names, kept |
| colors | `terminalColours.ts`, `WindowColours` |
