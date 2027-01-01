# Extension architecture

Choose the process and owner before changing a boundary. See the [VS Code](islands/vscode.md) and
[JetBrains](islands/jetbrains.md) islands for the responsibilities inside each client.

Both clients follow the [editor design](spec/design.md) and use the [Framework daemon API](../framework/spec/interfaces/daemon-api.md).

## JetBrains

The Kotlin client (`extension/jetbrain/`) runs in the IDE process. Each package owns one island.
`extension/jetbrain/islands.json` lists the dependencies between them (JB-21).

The remaining sections cover VS Code.

## Processes

For VS Code, distinguish the workspace host, the local UI host and the sandboxed panel page.
Only the workspace host connects to the daemon. WIN-10 to WIN-13 cover connection and recovery.
WIN-21 covers shutdown.

**A remote window.** The workspace extension runs on the remote host and uses the Facade Framework of that host's Facade
home; the Window Component stays on this computer (EXT-6).

**The Window Component.** Only an extension of the UI host runs where the window is. The Window Component gives the
window an identity that outlives a reload, and holds the terminal objects of the window's agent tabs, so that a new
extension host can close the tabs an earlier one left (WIN-31, WIN-34). It answers four commands that no menu or palette
shows (CMD-15). The workspace extension installs it with its extension pack (DEV-11); without it, the window works and
leaves stale tabs open.

**The page.** The panel's page draws what the host sends it and tells the host what the person did; the host decides
everything else, from the cards' order to the words on them (VIEW-58).

## Islands

An island owns its data and controls which names each caller may use. The root wires the islands.
Keep the 0.1.5 upgrade adapter separate from ordinary startup.

## Rules

### The island map

| ID | Rule |
| --- | --- |
| ISL-1 | THE map MUST name exactly one owner for every `.ts` file under `extension/vscode/src` outside `test/`: the root, the migration adapter, the shared contracts or one small island; IF the map names a file that does not exist, THEN the check MUST fail. |
| ISL-2 | WHEN a file imports from a file of another owner, THE import MUST take only names that the map's `interfaces` entry of the target file offers the importer's owner, MUST NOT be a wildcard or whole-module import, AND every offered name MUST be used by its owner. |
| ISL-3 | THE medium islands MUST NOT depend on each other in both directions. |
| ISL-4 | WHEN the checks build the source graph, THEY MUST count type-only imports, re-exports, `import()` types, `require` and dynamic `import()` with the names they take; IF a module specifier is computed, THEN the check MUST fail. |
| ISL-5 | EVERY production file MUST be reachable from `extension.ts`, `host/window.ts` or `webview/panel.ts`, AND a production file MUST NOT lie in a folder `ptyd/`, `transport/`, `clis/`, `schema/` or `contract/`. |
| ISL-6 | THE files under `host/migration/` and `host/legacyCutover.ts` MUST be reachable from `extension.ts` AND MUST NOT be reachable from `host/window.ts` or `webview/panel.ts`. |

### Layers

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

| ID | Rule |
| --- | --- |
| ISL-7 | EVERY production file MUST belong to a layer (`extension.ts`, `host`, `ui`, `webview`, `core`, `record`, `base`) AND MUST import only its own layer or the layers `MAY_IMPORT` lists for it. |
| ISL-8 | THE module `vscode` MUST be imported only by `extension.ts` and by files of `host` and `ui`. |
| ISL-9 | WHEN a file outside `webview` imports from `webview`, IT MUST import `webview/protocol.ts` only; THE files of `webview` MUST NOT import a package. |
| ISL-10 | THE production files MUST have no import cycle, type-only imports included. |
| ISL-11 | THE files under `host/terminal/` MUST NOT import any file of `ui` but `ui/presentation.ts`. |

### Processes

| ID | Rule |
| --- | --- |
| ISL-12 | THE workspace extension MUST declare `extensionKind` `["workspace"]`, AND only the workspace extension host MUST connect to Facade Framework, that of its machine's Facade home. |
| ISL-13 | THE Window Component MUST declare `extensionKind` `["ui"]`, `api` `none` and no `contributes`, MUST carry no native program, AND MUST answer only its four window commands, each only WHEN the session it is given is the window's `vscode.env.sessionId`. |
| ISL-14 | THE build MUST make exactly three bundles: `dist/extension.js` and `dist/window.js` for Node and `dist/webview/webview.js` for the browser, the only file of `dist/webview/`; EACH MUST hold every module it runs but `vscode`. |
| ISL-15 | THE bundles MUST NOT hold a module of 0.1.5's execution engine or `node-pty`. |

### Operations that span islands

| ID | Rule |
| --- | --- |
| ISL-16 | WHEN the workspace extension activates, THE root MUST first apply WIN-38 and, where WIN-38 reloads the window, start nothing else; otherwise it MUST find the Facade home, then read the 0.1.5 predecessor, then start and connect to Facade Framework, then stop the workspace's 0.1.5 agents, then open the roster, then start the terminal view, then the locations, the machines and agents watches, the panel and the terminals' environment, AND MUST set `facade.implementation` to `framework` only after all of them succeeded. |
| ISL-17 | WHEN the agents watch has loaded the workspace, THE extension MUST restore the workspace's Pins, then resume the 0.1.5 agents it stopped, then retire the earlier extension host's tabs once the pinned tabs have opened. |
| ISL-18 | IF a step of activation fails, THEN THE root MUST dispose every part already made in reverse order AND MUST log the step that failed. |
| ISL-19 | WHEN the workspace extension deactivates, THE root MUST use one deadline for Pin restoration and the configured stop. IF recovery finishes with time remaining and the selection has targets, THE root MUST dispatch the selection once and await its receipt within that deadline. THE root MUST then dispose every part in reverse order. |
| ISL-20 | THE extension MUST write each of its files from one island: the roster, Pin recovery, Pin restoration, URI ledger and window records from Roster and Pins; the cutover journal from the migration adapter; the window token, remembered home, owner claims and retired terminals from the Local Window Component, AND MUST NOT write `facade.json`, which Facade Framework writes (CMD-12). |

## Why it works this way

- **A Window Component apart from the workspace extension.** In a remote window the workspace extension runs on the
  remote host, where it cannot see the window's own session, its log folder or the terminal objects of its tabs. A UI
  extension sees them, so the window's identity and its stale tabs are the component's.
- **No CLI in the editor.** Facade Framework runs every CLI (KAPI-4),
  so the editor's extension host can reload, crash or update without ending an agent, and Shell, VS Code and other
  agents see the same agents.
- **A page that only draws.** The host holds one model and decides every card from it; a page shown again starts from
  the host's state and can never disagree with it.
- **Rules a test checks.** The island map and the layers are checked by `npm test` on every pull request, so a private
  import or a cycle fails before review, as the Framework's crates enforce theirs through Rust's visibility.

## Not done

- The extension has no execution engine of its own: no PTY backend, no supervisor, no CLI wiring. It reads the 0.1.5
  supervisor only to upgrade a workspace from it (WIN-22).
- The page applies no rule and imports no package.
- The Window Component offers no API to other extensions, contributes nothing and starts no agent.
- Medium islands do not call each other both ways; the root wires them.

## Island index

`extension/vscode/islands.json` lists the files and permitted imports for each VS Code island.

## Interfaces between processes

| Between | Interface | Defined in |
| --- | --- | --- |
| The workspace extension and Facade Framework | Daemon API v1: `hello` as an editor, then calls and the watches `agents`, `machines` and `attach` | CALL-1 to CALL-14; Daemon API |
| The workspace extension and the Window Component | The commands `facade.window.identity`, `facade.window.terminalOwner`, `facade.window.legacyInstance` and `facade.window.terminals`, uncontributed, each checking the editor session | `extension/vscode/src/base/windowIdentity.ts`; CMD-15, WIN-31, WIN-35 |
| The workspace extension and the page | Webview messages: the host sends `state`, `outcome`, `details`, `inspected` and `scrolling`; the page sends `ready`, `act`, `inspect`, `motion` and `error`, each for its page generation | `extension/vscode/src/webview/protocol.ts`; VIEW-57, VIEW-63 |
| The workspace extension and the editor | VS Code's public API: the panel's webview view, Quick Picks, editor terminals as Pseudoterminals, notifications, workspace state | DEV-1, DEV-2 |
| The window's terminals and Facade Framework | Shell, `facade`, run in a terminal of the window; the window gives its terminals `FACADE_HOME` where its Facade home is set | TAB-39, Shell |
| The migration adapter and the 0.1.5 supervisor | Read-only requests to the released supervisor of the same Facade home, during the upgrade alone | WIN-24, WIN-26 |

## Change guide

Check host responsibilities by hand (ISL-12). No automated test verifies the full
activation order or which island writes each file (ISL-16 through ISL-20).

- **A new file.** Add it to its owner in `extension/vscode/islands.json`; `npm test` fails until it has one (ISL-1).
- **A new import between islands.** Offer the name to the importer's owner in `interfaces`, and take the grant away
  with the last import that uses it (ISL-2). A dependency that would close a loop between medium islands goes through
  the root instead (ISL-3).
- For a new dependency between layers, update the [layer table](#layers) and its enforcement in the same change.
- Check new processes, bundles and entry points against the build, packaging and reachability checks.
- For a new operation across islands, specify its order under ISL-16 to ISL-19 and wire it in the root.
- **Docs.** Update the affected boundary or rule only when it changes.

## Pitfalls

- **A grant nobody uses fails the test.** Removing the last import of a name means removing its grant too (ISL-2).
- **A computed `require` or `import()`.** The graph cannot follow it, so the check refuses it rather than miss an edge
  (ISL-4).
- **The Window Component as a dependency.** In a remote window VS Code activates the workspace extension before it
  installs a local dependency, and an unmet dependency blocks activation with no reload offered; the component is
  installed through the extension pack instead (DEV-11).

## Inconsistencies and open questions

- **(ISL-6) covers only part of the migration adapter.** The test keeps `host/migration/` and `host/legacyCutover.ts` out of
  the Window Component and the page, not the adapter's other files (`host/implementation.ts`, `host/legacyPins.ts`,
  `host/pins.ts`, `base/ptydRegistry.ts`).
- **Reached is not called.** ISL-5 counts a file as reached when it is imported, so code that nothing calls passes:
  `AgentDeps.locations` in `host/framework/agents.ts`, which nothing reads, and the 0.1.5 supervisor's
  `conversations` request in `host/migration/supervisor.ts`, which nothing sends. Neither is behavior of 0.1.6, and
  no rule describes it.
