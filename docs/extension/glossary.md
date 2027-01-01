# Glossary

Choose editor terms for code, tests, logs and visible text. Keep the [Framework meaning](../framework/glossary.md)
of shared terms. For command titles see [commands](spec/vscode/commands.md) and for wording see
EXT-12 to EXT-14.

## Products and parts

| Use | Means | Not these |
| --- | --- | --- |
| Facade Code | The umbrella name people see. Its maintained sub-products are Facade Framework and Facade Extension. UI and public texts name a sub-product only where the reader needs to know which part (a version, an update, a reinstall); otherwise they say Facade Code. Developer documents and code use the sub-products' names | Facade Extension or Facade Framework, in a text a person sees where the part does not matter |
| Facade Extension | The VS Code extension: VS Code's entry point to Facade Framework, in two parts, the workspace extension and the Window Component. It runs no CLI itself. As Facade Framework | the extension (in a person's words), Facade (alone) |
| workspace extension | The part of Facade Extension that runs in the window's workspace extension host, on this machine or a remote one: the panel, the pickers, the agent tabs and the connection to Facade Framework | execution component, runtime component |
| Window Component | The part `facadecode-window` that runs where the window is, even for a remote window: it gives the window its identity and closes stale agent tabs. Its store name is Facade Code Window Component | window extension, local component |
| Facade Framework, VS Code, Shell, MCP entry point | `../framework/glossary.md` | Framework (alone, for the product), Orchestrator |
| machine | One Facade home and its Facade Framework | node, host (for this) |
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
| details | The session name, reference, start time and location shown when you select the card's ⓘ | tooltip, hover |
| card menu | The native menu opened from a card's gear, with Shift+F10, or with the menu key | context menu (in a person's words), popover |
| badge | A count in a round label: the activity bar's count of shown cards whose dot is yellow or red, or a picker row's number of agents | - |
| empty state | What the panel shows while it has no card to show, with its buttons | - |
| failure page | The page in place of the cards when Facade Framework could not start | error view |

## Agents and their tabs

| Use | Means | Not these |
| --- | --- | --- |
| agent, managed agent, run, session | `../framework/glossary.md` | - |
| agent tab | The editor tab that shows an agent's terminal: an Attach of the agent | terminal (alone), editor |
| Attach | View an agent’s live terminal and type into it. Keep this term out of user-facing text | adopt, take over |
| hide | Close an agent's tab: the agent runs on and its card stays | close (for the agent), detach |
| name | An agent's label, which may repeat; Facade Framework names an agent that has none (LIFE-9) | title (for this) |
| title | The terminal title the agent's CLI set, which the pickers show; the details never show it | session name |
| reference | An agent's copyable address, such as `a3@devbox`: Facade Framework's agent reference | ID, handle |
| state | A card gives each state its own dot and sentence, such as `Working…` or `Ready for input` | status |
| Reconnecting… | A card's word for an agent whose machine cannot be reached now | offline, disconnected (on a card) |
| turn | The work after someone sets an agent working: the person's Enter, a message, `facade send`, the first prompt | - |
| result | A 🔔 notice from Facade Framework; a card's second line shows what follows its title | - |
| Facade tools | An agent's CLI's Facade Framework tools; a card says `Error: Facade tools unavailable` | MCP (alone), collaboration |
| saved CLI session | A session a CLI saved itself that no agent used, which Resume Agent lists under `Saved CLI Sessions` | conversation |
| start, stop, resume, end | `../framework/glossary.md` | launch, terminate, restore, restart, finish |
| Pin | Keep an agent on the workspace's list of agents to resume when it reopens. Unpin takes it off | favorite |
| pin mark | The editor's own pin on an agent tab, kept in step with the agent's Pin | Pin (for this), native pin |
| Pin restoration | When a window opens, the resume of the workspace's Pins that no running agent holds | restore (alone) |
| roster | The workspace's saved list of its agents and Pins, one file its windows share | member list |

## Filters and pickers

| Use | Means | Not these |
| --- | --- | --- |
| picker | A native Quick Pick the extension opens: Filter Agents, New Agent, Resume Agent, Go to Agent and Manage Machines | menu, dialog |
| filter | What the panel shows: All, Auto, or the checked folders | view, scope |
| All | The filter that shows every running agent on every reachable machine | All Agents |
| Auto | The filter of the agents in the workspace's folders and their worktrees; the default in a window with a folder | This Workspace |
| location | A machine and folder, here a repository, a worktree or a folder | place, directory |
| repository | A location that is a Git repository's main folder (`main` on the wire) | main checkout, repo |
| worktree, folder, home folder | As Facade Framework; pickers write the home folder `~` | directory, dir |
| New Location | New Agent’s option to choose an unlisted folder, asking for a machine when several are available and a worktree for a repository | - |

## Windows, homes and settings

| Use | Means | Not these |
| --- | --- | --- |
| window | A VS Code window | - |
| workspace | The VS Code context whose windows share its agents and Pins. It remembers the agents started or resumed there and its Pins. Opening an agent adds nothing (AGENT-2) | logical window, member window |
| Facade home, home folder | `../framework/glossary.md` | root, base (for this) |
| `Facade Code: Home` | The setting `facade.home`: a window's Facade home, over `FACADE_HOME` and `~/.facade` | Home (alone) |
| extension folder | `extension/` in the Facade home: the extension's own files | - |
| settings file, settings, entry, problem | `facade.json` in the Facade home, what it holds, one of its `clis`, one thing wrong in it | configuration file, config |
| built-in CLI | A CLI Facade Framework knows by itself (SET-6) | default CLI |
| custom program | An entry of type `custom`: a program of the person's own (START-24) | adapter |
| window identity | What the Window Component tells the workspace extension of its window: a token kept across reloads | window ID |
| stale agent tab | An agent tab that an earlier extension host of the same window left behind | orphan tab |
| startup failure | A window whose Facade Framework could not start: the failure page and one notification | - |
| legacy implementation | 0.1.5's TypeScript execution service, ptyd and its supervisor | ptyd (in a person's words) |
| upgrade from 0.1.5 | A workspace window's first activation of 0.1.6: it stops the workspace's legacy agents, resumes them in Facade Framework and keeps their Pins | cutover, migration (in a person's words) |

## VS Code's words

VS Code's own words keep their meaning in its surfaces.

| Use | Means | Not these |
| --- | --- | --- |
| notification | VS Code's toast, which the extension shows in one presentation (EXT-10). Facade Framework's "notification" is a JSON-RPC request without a response | toast, popup |
| dialog | VS Code's modal message, which waits for an answer | popup |
| Quick Pick, Input Box | VS Code's picker and its one-line text box | dropdown, prompt |
| Command Palette, title bar, `…` menu | VS Code's command list, the view's title bar and its More Actions menu | - |
| context key | A value VS Code's `when` clauses read, which the extension sets | - |
| Restricted Mode, virtual workspace | VS Code's modes for an untrusted folder and for files that are not on a disk | - |

## Existing identifiers

Use the preferred term when changing an older internal identifier. Preserve a published name or stored
filename unless the storage contract and its compatibility plan change too.
