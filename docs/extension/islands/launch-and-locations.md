# Launch and locations

## Guide

Launch and locations is the island that knows where agents work and starts new ones there. It reads the locations
Facade Framework reports, for the workspace's folders and for each running agent's folder, and keeps them for the
panel and every picker. It draws a location as a picker row, the same way in every picker. And it takes New Agent from
its first row to its one start, with the environment a start on this machine carries, the variables the window's
terminals get, and Install 'facade' Command in PATH. Its behavior is [pickers](../spec/pickers.md) (PICK-n) and, for
the environment and the install, [terminals](../spec/terminals.md) (TAB-39 to TAB-44). It is an island of its own
because the panel and the pickers read locations from its one memory: a running agent's folder is read once, as its
agent appears, and a location is named the same way wherever it shows.

It has three parts, as `extension/islands.json` names them:

| Part | Files (`extension/src/`) | Holds |
| --- | --- | --- |
| Directory catalog and history | `host/framework/catalog.ts` | The locations read for the workspace's folders and for each other folder, the workspace's catalog, and New Agent's two preferences |
| Location rows | `ui/pickers/location.ts` | A location's icon, name and context, its row and badge, the rows grouped by machine in the pickers' order, and the editor's internal look |
| New Agent flow | `ui/pickers/newAgent.ts`, `ui/pickers/launchLocation.ts`, `host/framework/environment.ts`, `host/terminals.ts`, `base/terminalEnvironment.ts` | New Agent with its Location, New Location and Name steps, and the window's kept CLI lists; the environment of a start, resume or CLI list on this machine; the window's terminals' variables; Install 'facade' Command in PATH |

```mermaid
flowchart LR
    root["Root: activateFramework"] -->|"refresh, agentAt"| catalog["Directory catalog and history<br/>FrameworkLocations, LaunchLocationHistory"]
    root --> env["New Agent flow: environment<br/>startEnvironment, facadeInTerminals, FacadeCommand"]
    catalog <-->|"location.list"| link["Facade Framework connection"]
    panel["Panel and pickers"] -->|"newAgent, prefetchClis"| flow["New Agent flow<br/>newAgent, CliLists, chooseLocation"]
    panel -->|"LocationCatalog"| catalog
    panel --> rows["Location rows<br/>byMachine, locationItem, placeTextOf"]
    flow -->|"locationAt, readFolder, refresh, preferences"| catalog
    flow --> rows
    flow -->|"cli.list, through the root"| link
    flow -->|"start, through the root"| agents["Workspace agents<br/>FrameworkAgents.start"]
```

### What it owns

- In memory, for the window's life: the last read of the workspace's folders, the workspace's catalog made from it,
  and for each other folder read, the location at exactly its path, or none. A worktree's location carries its
  repository's name and main folder, from the same read. `CliLists` keeps New Agent's last `cli.list` answer for
  each machine and folder (PICK-18).
- In the workspace's state: the last CLI a person's accepted start used, `facade.launch.cli`, and this machine's last
  folder, `facade.orchestrator.launchLocations.<machine ID>` ([storage](../spec/interfaces/storage.md), PICK-23).
- While New Agent shows: its location, its name, the CLI list of that location, a path typed for each machine and a
  branch typed for each folder.
- The variable `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL` in the window's environment variable collection
  ([TAB-41](../spec/terminals.md)), and the context key `facade.facadeCommandMissing`
  ([TAB-42](../spec/terminals.md)).
- The words of New Agent and its steps (PICK-15 to PICK-28), among them `Could not read locations: {0}.`; a refused
  start's `Could not start {0}: {1}.` ([AGENT-5](../spec/workspace-agents.md)); and
  `Could not install the 'facade' command in PATH: {0}.` ([TAB-44](../spec/terminals.md)).

It keeps nothing on disk of its own. Install 'facade' Command in PATH, once the person confirms, writes the person's
shell startup files or, on Windows, the stored user PATH ([TAB-44](../spec/terminals.md)).

### Boundaries

It never does these:

- Run Git or work out a folder's kind: a location is what `location.list` reports on the folder's machine
  ([EXT-17](../spec/overview.md)), and a folder not read yet, or that cannot be read, shows as a plain folder.
- Make a worktree: New Location's branch goes into the start's `worktree`, and Facade Framework makes the worktree as
  the agent starts ([LIFE-34](../../framework/spec/lifecycle.md)).
- Send `agent.start`, add an agent to the roster or open its tab: New Agent's one start goes to Workspace agents,
  which does those ([AGENT-4](../spec/workspace-agents.md)).
- Ask another machine while New Agent opens without a menu target (PICK-58). Only Location asks for a folder
  of that machine's agents that memory does not know, a chosen location's `cli.list` and a typed path's
  `location.list` (PICK-15, PICK-25, PICK-27).
- Take where New Agent starts from the panel's filter (PICK-16).
- Drop a folder's locations from what the pickers and Auto use because its read failed: the folder keeps what memory
  had (PICK-56).
- Change the PATH of the extension host or of the window's terminals: Install changes the person's own startup files
  or user PATH, and only after they confirm ([TAB-41](../spec/terminals.md), [TAB-43](../spec/terminals.md)).

### Who it talks to

| Who | How | Where it is defined |
| --- | --- | --- |
| Root, `host/framework/index.ts` `activateFramework` | Makes `FrameworkLocations` with the workspace's folders, their changes and `location.list`, and `LaunchLocationHistory` with the workspace's state; calls `refresh` as the window starts and `agentAt` for each agent the agents watch adds, notifying their failures; gives New Agent its dependencies; calls `startEnvironment` for each start, resume and CLI list on this machine and `facadeInTerminals` once; makes `FacadeCommand` and registers its command | [Interface](#interface); [ISL-16](architecture.md) |
| Facade Framework connection | `location.list` through the `list` the root gives; `cli.list` through the root's `listClis`, with `env` on this machine | [Facade Framework interface](../spec/interfaces/framework.md) |
| Workspace agents | New Agent's start goes to `FrameworkAgents.start` through the root's `start`; once Facade Framework accepts it, the root calls `rememberStart` | [workspace agents](workspace-agents.md) |
| Panel and pickers | Agent pickers makes the window's `CliLists`, opens New Agent with `newAgent`, calls `prefetchClis` once the workspace has loaded and `CliLists.refresh` for this machine when facade.json changes; the panel's model, Filter Agents, Resume Agent, Go to Agent and a card's details read locations through `LocationCatalog`; their rows use `byMachine`, `locationItem`, `badgeButton`, `nativeLook` and `placeTextOf` | [pickers](../spec/pickers.md) |
| VS Code | Quick Picks and Input Boxes, the folder dialog, the workspace's folders and state, the `terminal.integrated` settings, the environment variable collection, a modal dialog, `setContext` | - |
| The person's shell, or Windows | Install reads and appends the startup files, or reads and writes the stored user PATH through `powershell.exe` | [TAB-44](../spec/terminals.md) |

#### Depends on

- Shared modules: `core/ports.ts` for `LocationCatalog`, `MachineLocation`, `FolderRead` and `LaunchPreferences`;
  `core/names.ts` for `placeText`, `leadingRepository` and `normalizeName`; `base/files.ts` for comparing paths;
  `ui/pickers/stepping.ts` for `Flow` and `pickLoaded`; `ui/presentation.ts` for `plainText`, `cliIcon`,
  `agentCountText` and `inDevin`; `ui/catalog.ts` for `COMMANDS` and `CONTEXT`; `host/notify.ts` for Install's failure;
  `record/paths.ts` for `FACADE_HOME_VARIABLE`; `base/errors.ts` and `base/json.ts`.
- The generated `base/frameworkProtocol.ts` for the types of `location.list`, `cli.list` and `agent.start`, and for
  `MachineInfo`.

### How it works

| File | What it does |
| --- | --- |
| `host/framework/catalog.ts` | `FrameworkLocations` reads the workspace's folders and single folders with `location.list`, keeps what each read reported, publishes the workspace's catalog and answers from memory; `LaunchLocationHistory` reads and writes New Agent's two preferences |
| `ui/pickers/location.ts` | `placeTextOf` names a location by its own machine's paths; `locationItem` and `badgeButton` draw its row and badge; `byMachine` groups rows by machine in the pickers' order; `nativeLook` asks for the editor's internal look |
| `ui/pickers/newAgent.ts` | `newAgent`: the start folder, its CLIs, the Options rows, the Name step and the one start; `CliLists`, the window's last `cli.list` answer for each machine and folder; `prefetchClis`, the start folder's list kept as the window starts |
| `ui/pickers/launchLocation.ts` | `chooseLocation`, the Location step; `newLocation`, `pickMachine`, `folderOn`, `localFolder` and `remoteFolder`, New Location's steps |
| `host/framework/environment.ts` | `startEnvironment`, the `env` of a start, resume or CLI list on this machine; `facadeInTerminals`, the window's terminals' variables; `FacadeCommand`, Install 'facade' Command in PATH |
| `host/terminals.ts` | `destinationEnvironment`: a folder's terminal settings as layers over the extension host's environment |
| `base/terminalEnvironment.ts` | `composeEnvironment` merges the layers as the editor's terminal does, names caseless on Windows, then drops `ELECTRON_RUN_AS_NODE` and sets `TERM_PROGRAM` and `COLORTERM` |

**Reading the workspace's folders.** `refreshWorkspace` sends one `location.list` on this machine with the path of
every workspace folder: as the window starts, as the folders change, as an agent appears on this machine outside all
of them (`agentAt`), and when `refresh` is called, by the Location step, Go to Agent and a card's details. Where that
call fails and the workspace has several folders, `readLocations` reads each folder on its own: a folder read replaces
its rows; one that fails keeps the rows it last reported, and its failure goes to the log; where every folder fails,
the first call's error goes to the caller. A read that starts while another runs supersedes it, and agents that appear
while one runs share one more read after it (`refreshAfterPending`). Each read that completes sets the location at
each path (`setWorkspaceRows`) and the catalog that `snapshot` answers, then fires `onDidRemove` for the locations
gone and `onDidChange`.

**Reading one folder.** `readFolder` sends `location.list` for one folder on its machine, with `scope` naming another
machine, shares a read of the same folder under way, keeps the location at exactly that path, or none, and fires
`onDidChange`. The answer also supplies the main and linked checkouts to the Worktree picker (PICK-28). The workspace host can resolve symbolic links in its own folders. Where a peer reports no exact
match for the requested path, New Agent keeps that path. A worktree's location takes its repository's name and
main folder from the `main` row of the same
answer (`repositoryOf`). `agentAt` reads each running agent's folder once, as the agents watch first reports the
agent, where memory does not know the folder (PICK-54). `locationAt` and `placeOf` answer from memory: the
workspace's locations first, then the folder's own read; `placeOf` answers a plain folder where neither knows it. On
this machine a path is compared after `path.resolve`, in lower case on Windows and macOS; another machine's paths are
compared as written.

**Drawing a location.** `placeTextOf` gives a location's icon by its kind, its folder's name and its context, with
this machine's home folder as `~` (PICK-5). `byMachine` groups the rows by machine, this machine first, and orders each
machine's rows with `inPickerOrder` (PICK-3, PICK-4). `locationItem` shows a count as a badge from `badgeButton` where
the picker has the look, else in the description (PICK-6, PICK-8). `nativeLook` sends the Quick Pick's internal
`update` the property `hideCheckAll: true`, and wraps `update` so that every row button sent afterwards is
`alwaysVisible`; it answers false where `update` is missing or throws.

**New Agent.** New Agent Here supplies the card or folder location and the card’s preferred CLI (PICK-58). The ordinary command chooses its starting location as follows. `newAgent` shows one busy step and fills it once (`pickLoaded`). `initialTarget` takes this machine's
last folder where `isFolder` finds a folder there, else the workspace's first folder it finds there, else the home
folder; its location
comes from `locationAt`, else from one `readFolder` (PICK-16, PICK-17). Its CLI list comes from `CliLists`: one kept
for that machine and folder is drawn at once and asked for again, the answer kept for the next New Agent; with none
kept, one `cli.list` is asked before drawing. The step keeps its list while the person names the agent or goes back,
and a chosen location's list comes the same way (PICK-18). `prefetchClis` keeps the start folder's list once the
workspace has loaded. `cliRows` draws the usable CLIs; on this machine, `No Usable CLI` where none is usable; the
placeholder where the location or its CLIs cannot be read, or another machine has no usable CLI; and the Options rows
(PICK-18, PICK-20). The settings file's problems on this machine, each entry's own and the whole file's
(`settingsProblemsOf`), are no rows: `CliLists.unsaid` keeps those the window has said, and `settingsProblem` says
each new one in a warning with Edit in facade.json. `Location` runs `chooseLocation`, which shows the step at once
through `pickLoaded`. Filter Agents and Location share folder rows and ordering under machine headings.
Location also includes workspace folders and the current selection. During this Location flow, `refresh`
passes complete repository reports to the picker as they arrive. If the selected repository has no report yet,
Location stays busy while `readFolder` reads that folder on its machine. Back and Escape remain available.
`chooseWorktree` shows the rows together and reuses them on Back (PICK-24, PICK-25, PICK-28). `New Location...` asks for the machine where the machines watch lists
another, each with its state (`pickMachine`), then for the folder: VS Code's folder dialog on this machine
(`localFolder`), or a typed path that Facade Framework reads on that machine, a read it cannot make saying its reason
under the box (`remoteFolder`). Both paths use the same Worktree picker. Only `New Worktree...` requests a branch (PICK-26 to PICK-28). Choosing a
CLI closes the picker and calls the root's `start` once, with the CLI, the folder, the machine's selector, the name
and the branch (PICK-21).

**The environment.** `startEnvironment` composes, for a folder on this machine, the extension host's environment, the
folder's `terminal.integrated.env.<platform>` and the default terminal profile's `env` (`destinationEnvironment`,
`composeEnvironment`). It then sets `CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL` where no layer set it, and `FACADE_HOME`
([TAB-39](../spec/terminals.md), [TAB-40](../spec/terminals.md)). `facadeInTerminals` removes the PATH an earlier
version gave the window's terminals and sets the switch for them ([TAB-41](../spec/terminals.md)). `FacadeCommand`
checks, as it is made, whether a `facade` is on the PATH the window's terminals start with or its own change is in
place, and sets `facade.facadeCommandMissing`. Install asks first, then writes the startup files or the user PATH
([TAB-42](../spec/terminals.md) to [TAB-44](../spec/terminals.md)).

## Reference

### Interface

Exports other islands use, from `extension/islands.json` `interfaces`:

| Export | File | Used by | What it is |
| --- | --- | --- | --- |
| `FrameworkLocations` | `host/framework/catalog.ts` | Root, and through it Panel and pickers as `LocationCatalog` | The window's locations: the workspace's catalog and each folder read |
| `LaunchLocationHistory` | `host/framework/catalog.ts` | Root, which gives it to New Agent as its `preferences` | The last CLI and this machine's last folder, in the workspace's state |
| `folderGone` | `host/framework/catalog.ts` | Root, which gives it to `FrameworkLocations` as its `gone` | Whether a workspace folder whose read failed is gone from this machine's disk (PICK-56) |
| `isFolderOnDisk` | `host/framework/catalog.ts` | Root, which gives it to New Agent as its `isFolder` | Whether a path is a folder on this machine's disk, for the start folder (PICK-16) |
| `startEnvironment` | `host/framework/environment.ts` | Root | The `env` of a start, resume or CLI list on this machine |
| `facadeInTerminals` | `host/framework/environment.ts` | Root | The window's terminals' variables |
| `FacadeCommand` | `host/framework/environment.ts` | Root | Install 'facade' Command in PATH and its context key |
| `newAgent`, `LaunchPickerDeps`, `CliLists`, `prefetchClis` | `ui/pickers/newAgent.ts` | Agent pickers | New Agent and what it needs; the window's kept CLI lists, and the start folder's list asked for once the workspace has loaded |
| `placeTextOf` | `ui/pickers/location.ts` | Agent pickers, Webview | A location's icon, name and context |
| `machineIcon` | `ui/pickers/location.ts` | Agent pickers, New Agent flow | The same native local and remote icons in Manage Machines and New Location |
| `byMachine`, `projectRows`, `locationItem`, `badgeButton`, `nativeLook` | `ui/pickers/location.ts` | Card model and filtering | Filter Agents' location rows, their badges and the look |

Between the island's own parts: `byMachine`, `projectRows`, `locationItem`, `nativeLook` and `placeTextOf` (Location rows to New
Agent flow).

`FrameworkLocations` as other islands see it:

| Member | Does |
| --- | --- |
| `snapshot()`, `onDidChange` | The workspace's catalog: its folders, their locations and whether a read is under way; a change after each read |
| `workspaceLocations()` | The locations of the workspace's last read, each path once |
| `locationAt(machine, folder)`, `placeOf(machine, folder)` | From memory, at once: the location at exactly that path, or none; `placeOf` a plain folder for none |
| `readFolder(machine, folder)` | One `location.list` for that folder on its machine; rejects with Facade Framework's reason |
| `refresh(folders?)` | The workspace's folders read again, and the folders given; rejects only where none of the workspace's folders can be read |
| `agentAt(machine, folder)` | The root's, for each agent the agents watch adds (PICK-54, PICK-55) |
| `resolve(id)` | A workspace location by its ID, for a filter an earlier version saved |
| `removalOf(id)`, `onDidRemove` | The locations a read found gone; nothing outside the island reads them |

`LaunchLocationHistory`: `preferences()` answers `{ cli, localFolder }`; `rememberStart({ cli, machine, folder })`
saves the CLI and, for a start on this machine, the folder.

### Invariants

- Every location is a `location.list` answer from its folder's machine. A folder memory does not know is a plain
  folder until it is read.
- `snapshot`, `workspaceLocations`, `locationAt` and `placeOf` answer at once from memory and never call Facade
  Framework, so a picker can draw as it opens (PICK-13).
- One read of the workspace's folders publishes at a time: a newer one supersedes one under way. `readFolder` never
  runs two reads of one folder at once.
- A failed read leaves a folder's last locations in `workspaceLocations()` and in its own read (PICK-56); only the
  catalog of `snapshot()` drops them, as the pitfalls say.
- On this machine two paths are one folder after `path.resolve`, in lower case on Windows and macOS; on another
  machine only the same text is the same folder.
- New Agent Here... opens on the target machine (PICK-58). Otherwise only Location asks another machine about
  a folder of its agents that memory does not know
  and a location the person chose or typed there. Each step draws its rows once, the Location step only adding rows,
  and New Agent sends at most one start, only once a CLI is chosen. A kept CLI list is drawn as it was kept; an
  answer that comes after it reaches only the next New Agent.
- Only a person's start that Facade Framework accepted changes New Agent's two preferences (PICK-23).
- The extension adds no PATH to its own environment or to its terminals'; only Install, once confirmed, changes the
  person's PATH.

### Change guide

- **Files.** The three parts above. Their behavior is [pickers](../spec/pickers.md) and, for the environment and
  Install, [terminals](../spec/terminals.md); the preferences' keys are in [storage](../spec/interfaces/storage.md),
  and the calls in the [Facade Framework interface](../spec/interfaces/framework.md). A new export needs its grant in
  `extension/islands.json`.
- **Tests.** `npm test` from `extension/` runs `locations.test.ts` (reading locations), `pickers.test.ts` (rows, New
  Agent and its steps), `host.frameworkStart.test.ts` (the preferences), `terminalEnvironment.test.ts` (the
  environment's layers) and `installCommand.test.ts` (Install); `islands.test.ts` checks the grants. The editor
  journey `src/test/integration/framework.it.ts` checks the terminals' variables.
- **Docs.** The pages above, and this page's [Interface](#interface) for an export.

Read the code in this order:

1. `host/framework/index.ts` `activateFramework`: how the parts are made and wired.
2. `host/framework/catalog.ts`: `FrameworkLocations.refreshWorkspace`, `readLocations`, `setWorkspaceRows`,
   `readFolder`, `agentAt` and `locationAt`, then `LaunchLocationHistory`.
3. `ui/pickers/location.ts`: `placeTextOf`, `locationItem`, `byMachine`, `inPickerOrder`, `nativeLook`.
4. `ui/pickers/newAgent.ts`: `newAgent`, `initialTarget`, `CliLists`, `prefetchClis`, `cliRows`.
5. `ui/pickers/launchLocation.ts`: `chooseLocation`, then `newLocation`, `folderOn`, `localFolder`, `remoteFolder`.
6. `host/framework/environment.ts`, with `host/terminals.ts` and `base/terminalEnvironment.ts`: `startEnvironment`,
   `facadeInTerminals`, `FacadeCommand`.

### Pitfalls

- `readFolder` asks Facade Framework every time, unless the same read is under way. Ask memory first with
  `locationAt`, as New Agent, its Location step and Resume Agent do (PICK-17, PICK-25, PICK-32).
- `refresh` with folders reads the workspace's folders again too, so it is no way to read a few unknown folders.
- A folder's read never expires. A running agent's folder that changes kind, such as a folder that becomes a
  repository, keeps its first answer until something reads it again: Go to Agent and a card's details read their
  folders again, Filter Agents does not.
- Where the workspace's read falls back to one read per folder, a folder that cannot be read keeps its last locations
  in `workspaceLocations()`, which Auto and the Location step use, but leaves the catalog of `snapshot()`, which then
  fires `onDidRemove` for them as `deleted`. So a deleted folder stays listed in the Location step as it was last
  read, an open question of [pickers](../spec/pickers.md).
- `nativeLook` must run before a picker's rows are set. The Location step passes `pickLoaded` an `initial` function of
  the picker that calls it first, and passes `byMachine` its `separators`, so that the separators drawn stay as rows
  are added.
- `initialTarget` checks the last folder with `fs/promises` `stat` itself, not through its dependencies, so a test of
  New Agent's start folder needs a real folder on disk. `prefetchClis` runs it too, once the workspace has loaded.
- `CliLists.ask` keeps only the answer of the latest ask for a machine and folder, and a failed latest ask forgets
  the list: an answer that arrives late never replaces a newer one.
- The workspace's state may still hold `facade.launch.start` from an earlier build; nothing reads or writes it.
- `startEnvironment` reads the `terminal.integrated` settings for the folder on every call and starts no shell, so a
  variable that only a shell's startup file sets is not in the `env` ([TAB-39](../spec/terminals.md)).
- Install's change reaches only terminals opened afterwards, or on Windows a VS Code started again. `FacadeCommand`
  checks once, as the window starts, and a successful Install clears the context key itself.
