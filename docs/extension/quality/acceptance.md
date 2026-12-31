# Acceptance

## Guide

How a Facade Extension candidate is accepted: in real, isolated copies of VS Code, through the commands, pickers and
panel a person uses, with Facade Framework's real programs behind them. Automated tests ([testing](testing.md)) prove
the code; acceptance proves that the everyday paths work in the editor on the packages a person installs. The CLIs in
these journeys are fakes that record what they were given; real CLIs, real accounts and real machines are Facade
Framework's [acceptance](../../framework/quality/acceptance.md).

What the panel costs with hundreds of agents is measured in [performance](performance.md); no time to start, open or
reload and no other resource use is measured yet.

```mermaid
flowchart LR
    P["the candidate's packages"] --> U["unit and package checks"]
    U --> J["editor journeys on six targets:<br/>isolated VS Code, Facade Framework, fake CLIs"]
    J --> X["the upgrade from the published 0.1.5,<br/>a newer Framework taking over"]
    X --> R["remote windows:<br/>SSH and containers"]
    R --> H["by hand: WSL, the Marketplace,<br/>the look, real CLIs and other editors by the owner"]
    H --> E["a result recorded with its build"]
```

### Principles

1. **Three claims, kept apart.** The spec is complete when every decision is in its owning rule and every reference
   resolves; the code is complete when it does what the rules say, with tests; the product is accepted when the
   journeys pass in real editors on the supported combinations, with evidence. A type check, a mock or a journey with
   fake CLIs proves only what it ran.
2. **Everyday paths first.** Starting, opening, stopping and resuming agents, Pins across a reload and a close, two
   windows of one workspace, a remote window and the upgrade come first; an edge case gets a journey only once it has
   shown up ([ENG-1](../../framework/islands/engineering.md)).
3. **A result certifies its own build.** A result of another build, of the code before a merge or of part of a suite
   certifies nothing else; a queued or unfinished pull-request check is not a pass; a failed or interrupted attempt is
   kept as it is, never counted as a pass.
4. **Fakes prove the extension's side.** A journey with a fake CLI proves what Facade Extension and Facade Framework do
   with it. A CLI's own behavior is Facade Framework's to prove, in its
   [acceptance](../../framework/quality/acceptance.md).
5. **Isolated.** Every editor a journey starts is the official VS Code with its own profile, a temporary Facade home
   and fake CLIs ([DEV-24](../islands/engineering.md) to [DEV-30](../islands/engineering.md)); the owner checks other
   editors built on VS Code by hand. Real CLIs run only by the owner, in isolated state
   ([ENG-24](../../framework/islands/engineering.md)); nobody uses the owner's windows or agents
   ([ENG-23](../../framework/islands/engineering.md)).

### Journeys

`npm run test:integration` runs the parts marked *default* when `FACADE_IT_ONLY` is unset; the others run only when
named. Each part starts its own editors with their own Facade home; [testing](testing.md#integration-suite-inputs) lists
the inputs.

| Part (`FACADE_IT_ONLY`) | Default | What it does | Rules it checks |
| --- | --- | --- | --- |
| `journeys` | yes | For each of the six built-in CLIs: New Agent starts the preselected CLI, its card and tab appear and it runs in the folder; Stop Agent ends that agent alone; typed text reaches the CLI unchanged; a split of an agent's tab becomes an ordinary terminal; the page follows VS Code's Modern UI setting; Resume Agent restores the exact session and its Pin follows the tab's mark both ways; Pin and Unpin in the card menu; Auto, the empty filtered page and Go to Agent. With its Facade Framework tools, the agent starts two helpers that show in its creator's workspace and sends messages | [PICK-11](../spec/pickers.md), [PICK-15](../spec/pickers.md), [PICK-18](../spec/pickers.md), [PICK-21](../spec/pickers.md), [PICK-30](../spec/pickers.md), [PICK-39](../spec/pickers.md), [PICK-41](../spec/pickers.md) to [PICK-45](../spec/pickers.md), [AGENT-2](../spec/workspace-agents.md), [AGENT-4](../spec/workspace-agents.md), [AGENT-6](../spec/workspace-agents.md), [AGENT-12](../spec/workspace-agents.md), [AGENT-17](../spec/workspace-agents.md), [VIEW-6](../spec/panel.md), [VIEW-9](../spec/panel.md), [VIEW-12](../spec/panel.md), [VIEW-65](../spec/panel.md), [TAB-1](../spec/terminals.md), [TAB-10](../spec/terminals.md), [TAB-15](../spec/terminals.md), [TAB-26](../spec/terminals.md); Facade Framework's [MSG-21](../../framework/spec/messaging.md), [MSG-34](../../framework/spec/messaging.md) |
| `custom` | yes | A custom program, with every built-in turned off, starts exactly as configured | [PICK-18](../spec/pickers.md), [AGENT-4](../spec/workspace-agents.md); [START-24](../../framework/spec/startup.md) |
| `cross` | yes | An agent in one window starts a helper in another window's folder on this computer; the helper shows in its creator's workspace | [AGENT-2](../spec/workspace-agents.md), [PICK-11](../spec/pickers.md) |
| `conversion` | yes | With Keep all agents running selected, Pin and Unpin survive real reloads for each built-in, the first built-in's beside twenty other agents; a folder window that becomes a multi-root workspace keeps its agent running in one tab, and, as the new workspace starts a roster of its own, the journey pins it there again | [AGENT-21](../spec/workspace-agents.md), [AGENT-23](../spec/workspace-agents.md), [TAB-36](../spec/terminals.md), [WIN-21](../spec/window.md), [DATA-2](../spec/interfaces/storage.md) |
| `reopen` | yes | With Keep all agents running selected, closing and reopening the window retains the Pin, the session, the process and one tab; then the `lifetime` part | [AGENT-24](../spec/workspace-agents.md), [AGENT-21](../spec/workspace-agents.md), [TAB-36](../spec/terminals.md), [WIN-21](../spec/window.md) |
| `framework` | yes | The window runs on the Facade Framework of its Facade home; its terminal gets `FACADE_HOME` and the auto-install switch, no PATH, and its `facade list` shows the editor's agent; a stop from the command line and a crash keep the Pin, Resume Agent brings the agent back pinned, the person's Stop removes the Pin; a program asking its terminal's colors is told the theme's | [WIN-1](../spec/window.md), [WIN-4](../spec/window.md), [WIN-10](../spec/window.md), [TAB-20](../spec/terminals.md), [TAB-39](../spec/terminals.md), [AGENT-6](../spec/workspace-agents.md), [AGENT-13](../spec/workspace-agents.md), [AGENT-14](../spec/workspace-agents.md), [AGENT-21](../spec/workspace-agents.md), [PICK-39](../spec/pickers.md) |
| `lifetime` | yes | With Keep all agents running selected, the same process survives reload, close, reopen and daemon replacement; the reload after the agents watch lost its updates; the saved Pin restored at the end. `expiry` runs the same part | [WIN-20](../spec/window.md), [WIN-12](../spec/window.md), [WIN-21](../spec/window.md), [AGENT-23](../spec/workspace-agents.md); [LIFE-41](../../framework/spec/lifecycle.md) |
| `multi-window` | yes | Closing real local editor windows exercises all four close policies against workspace members and command-line agents inside and outside the workspace. Two windows reach the same agent and open their own views of it; the Window Component owns its window's session; both windows' Pins restore one stopped agent once, with its session; the person's Stop clears the cards, tabs and Pin and keeps the record; each window keeps its own filter | [AGENT-1](../spec/workspace-agents.md), [AGENT-13](../spec/workspace-agents.md), [AGENT-17](../spec/workspace-agents.md), [AGENT-23](../spec/workspace-agents.md), [PICK-12](../spec/pickers.md), [TAB-1](../spec/terminals.md), [TAB-20](../spec/terminals.md), [WIN-31](../spec/window.md), [DATA-4](../spec/interfaces/storage.md) |
| `shell-handoff` | yes | The same Shell process and worktree appear in the editor and survive the first close under the default policy. With Keep all agents running selected, the pinned process survives both windows closing until Shell stops it. Reopening restores the Pin once. Removing the record drops the Pin. The journey also checks Open Settings and Edit in facade.json. | [VIEW-9](../spec/panel.md), [TAB-1](../spec/terminals.md), [TAB-20](../spec/terminals.md), [TAB-26](../spec/terminals.md), [AGENT-17](../spec/workspace-agents.md), [AGENT-23](../spec/workspace-agents.md), [AGENT-30](../spec/workspace-agents.md), [CMD-10](../spec/interfaces/commands.md), [CMD-11](../spec/interfaces/commands.md) |
| `shared-attach` | with `FACADE_IT_FAKECLI` | Shell and VS Code share one agent's terminal, its grid and its input; with `FACADE_IT_ATTACH_UPGRADE`, a newer compatible Facade Framework takes over and the open tab recovers | [TAB-20](../spec/terminals.md), [WIN-14](../spec/window.md); [ARCH-20](../../framework/islands/architecture.md) |
| `missing-session-unpin` | no | On a real reopen, a Pin whose session the CLI deleted is removed with a notice, and an agent the person stopped is not started again | [AGENT-13](../spec/workspace-agents.md), [AGENT-29](../spec/workspace-agents.md) |
| `activation-failure` | no | The bundled program path points to a folder. The notification reports a startup failure and no agent starts | [WIN-15](../spec/window.md), [WIN-17](../spec/window.md), [VIEW-8](../spec/panel.md) |
| `incompatible-activation` | no | Facade Framework answers `hello` with no common version: the panel and New Agent refuse, and no agent and no store are made | [CALL-3](../spec/interfaces/framework.md), [WIN-16](../spec/window.md) |
| `remote-worktree` | no, Linux x64 | Shell starts an agent in a new worktree on a machine reached over SSH; a real VS Code window shows it and opens its terminal | [VIEW-9](../spec/panel.md), [TAB-20](../spec/terminals.md); [LIFE-34](../../framework/spec/lifecycle.md) |
| `pins` | no | With Keep all agents running selected, pinned and unpinned agents stay in two groups across three reloads: the pinned tabs alone come back, in the Pins' order, each marked before the next, the last in front with the selection on it; each way a person changes a Pin keeps card and tab agreeing | [TAB-26](../spec/terminals.md), [TAB-36](../spec/terminals.md), [AGENT-17](../spec/workspace-agents.md), [VIEW-41](../spec/panel.md) |
| `probe` | no | With Keep all agents running selected, observe keys typed while a pin mark borrows the focus, and covered tabs that cannot be brought back, with keyboard events sent through the editor's DevTools Protocol | [TAB-15](../spec/terminals.md), [TAB-26](../spec/terminals.md), [TAB-36](../spec/terminals.md) |
| `cutover-exited`, `cutover-live`, `cutover-uncertain`, `cutover-two-windows`, `cutover-prior-owner`, `cutover-separate-workspaces` | no | The published 0.1.5 pair and the candidate pair in one profile: see [the upgrade](#the-previous-build) | [WIN-22](../spec/window.md), [AGENT-31](../spec/workspace-agents.md), [DATA-9](../spec/interfaces/storage.md) |
| `upgrade-pair`, `update` | no | `cutover-exited` and `cutover-live`, as their acceptance cases name them | [WIN-22](../spec/window.md) |
| `install-pair` | no | The candidate's two packages installed into an empty profile; activation from that install, the Window Component's identity, and one New Agent that starts one agent | [WIN-1](../spec/window.md), [WIN-32](../spec/window.md), [PICK-21](../spec/pickers.md), [DEV-11](../islands/engineering.md) |
| `real-lifecycle` | no | `conversion` and `reopen` with a real CLI, in signed-in temporary state, run by the owner | [AGENT-21](../spec/workspace-agents.md), [AGENT-24](../spec/workspace-agents.md), [WIN-21](../spec/window.md), [DEV-31](../islands/engineering.md) |

`npm run test:remote` runs these scenarios, each on every host given:

| Scenario | What it does | Rules it checks |
| --- | --- | --- |
| `ssh` | The journeys of one window, in a Remote-SSH window | [EXT-6](../spec/overview.md) and the `journeys` rules |
| `local-ssh` | The local window's journeys, beside a container host | The `journeys` rules |
| `ssh-lifetime` | With Keep all agents running selected, an agent keeps its process and screen through the Remote-SSH window's reload, close and reopen | [WIN-21](../spec/window.md), [EXT-6](../spec/overview.md) |
| `ssh-multi-window` | Two Remote-SSH windows share one Facade home on the host | [AGENT-1](../spec/workspace-agents.md), [AGENT-23](../spec/workspace-agents.md), [EXT-6](../spec/overview.md) |
| `ssh-network` | Two Remote-SSH windows attach to one agent of this computer over an explicit SSH connection | [TAB-20](../spec/terminals.md) |
| `ssh-connect` | The workflow `Extension Remote SSH`, through `ci/check_remote_editor.sh`: ownership in an actual Remote-SSH workspace, with pinned editor, server and extensions | [EXT-6](../spec/overview.md), [WIN-31](../spec/window.md) |

`ssh-lifetime`, `ssh-multi-window`, `ssh-network` and `ssh-connect` need a Linux or macOS SSH host. `ssh-ssh`,
`ssh-local` and `hosts` run only against a 0.1.5 build.

### JetBrains journeys

`./gradlew ideTest` in `extension/jetbrain/` installs the packaged plugin in IntelliJ IDEA and runs these parts, each in
an IDE, a project and a Facade home of its own. Every part also checks that the IDE logged no internal error of the
plugin (JB-40).

| Part (`FACADE_IT_ONLY`) | What it does | Rules it checks |
| --- | --- | --- |
| `local` | Opens a project without showing the panel and starts an agent in the IDE's environment. Its tab shares the terminal's size with other views, keeps the history through changes of height, is found in any split or window, and follows the agent again after the service was lost. A crash gives one notice with its code and output. After quitting, only an agent of another folder still runs. A second IDE brings two Pins back, one with a session and one without. It verifies that the IDE associates facade.json with its schema, opens the file from Settings and cancels a prompt to apply changes made on another page. It closes the project with the default setting and with the option to keep all agents running, during a start and just before reopening, and gets the event that the IDE sends before a restart | [JB-14, JB-25, JB-30 to JB-35, JB-41](../spec/jetbrains.md) |
| `remote` | Adds a second Facade home as another machine through **Add Machine** in a tab, with a stand-in for OpenSSH. An agent there opens its tab without this computer's environment, and the tab follows it again after a short and a long loss. The removed machine is no longer saved | [JB-28, JB-33](../spec/jetbrains.md) |
| `interaction` | Opens commands directly and uses synthetic key and mouse events to exercise the controls. It starts an agent in a new worktree from **New Agent** and goes back level by level with Escape. Replacing **Filter Agents** or clicking outside discards the draft. Closing the details returns to the same row. Enter in the question before a removal keeps the machine. Cancelled settings change nothing | [JB-82, JB-102, JB-117, JB-126 to JB-128](../spec/jetbrains.md) |
| `upgrade` | The service of the published Facade Framework 0.1.1 runs an agent. The plugin upgrades the service, and the agent keeps running and opens in a tab beside a new one. Quitting leaves the older agent running | [JB-30](../spec/jetbrains.md) |

### The previous build

A workspace upgrades from the published 0.1.5 by itself ([WIN-22](../spec/window.md)), and a window keeps its cards and tabs while a newer
Facade Framework takes over ([WIN-14](../spec/window.md); [LIFE-43](../../framework/spec/lifecycle.md)). Both are
accepted against real earlier builds:

- **The upgrade from 0.1.5.** `FACADE_IT_RELEASED` names the published 0.1.5 pair and `FACADE_IT_CURRENT` the
  candidate's. `cutover-exited`: the legacy agents ended before the update; the saved Pin comes back once by its exact
  session, the unpinned session is not resumed and the engine introduction appears once. `cutover-live`: with the supervisor's registry entry
  removed and a third agent that never named its session, the reload finds the listener, stops all three, confirms
  their exits, resumes both sessions with the Pin kept, starts the third again in its folder with its name and shows
  the introduction once. `cutover-uncertain`: the supervisor cannot answer; Facade Framework serves the window,
  nothing is stopped and the Pin waits. `cutover-two-windows`: two
  candidate windows of one workspace recover once. `cutover-prior-owner`: a candidate window opens while the 0.1.5
  window still shows the agents, and takes them over. `cutover-separate-workspaces`: two workspaces on one Facade home
  upgrade in turn, the second keeping its processes and their input until it reloads. On a pull request, CI runs the
  six on `linux-x64` with the published 0.1.5 packages it downloads, and records their hashes.
- **A newer Facade Framework.** `shared-attach` with `FACADE_IT_ATTACH_UPGRADE`, a separately built compatible program
  of a higher version: Facade Framework takes over ([LIFE-43](../../framework/spec/lifecycle.md),
  [ARCH-20](../../framework/islands/architecture.md)) and the open tab recovers ([WIN-14](../spec/window.md)). Facade
  Framework's own build pairs are its
  [compatibility checks](../../framework/islands/engineering.md#compatibility-checks).
- **A refused version.** `incompatible-activation`: a `hello` with no common version leaves the window without agents
  and the home untouched ([CALL-3](../spec/interfaces/framework.md)).

### Failure surfaces

A failure is accepted where it happens, on the platform and in the state that make it:

| Surface | Rule | Where it is checked |
| --- | --- | --- |
| Windows startup errors | [WIN-17](../spec/window.md) | `windowsSecurity.test.ts`, with simulated native codes 225 and 226, a missing program and ordinary access failures; `host.activation.test.ts`, the block message and Learn More; `activation-failure`, an unusable program path |
| A failed start's words | [WIN-15](../spec/window.md) | `host.activation.test.ts`; `activation-failure`; `incompatible-activation` |
| Lost agent updates | [WIN-20](../spec/window.md) | `lifetime`: a reload after the agents watch lost its updates |
| Install 'facade' Command in PATH | [TAB-42](../spec/terminals.md) | `installCommand.test.ts`, with the PATH and its writer stood in for |
| The upgrade from 0.1.5 | [WIN-22](../spec/window.md) | The six `cutover-*` parts with the published 0.1.5 packages |

### Platforms

| Where | What runs |
| --- | --- |
| CI, every pull request the extension's checks select | On each of the six targets: unit tests, packaging and package checks, and the default journeys in VS Code 1.147.0; on `linux-x64` also the six upgrade parts and the installed candidate's checks |
| CI, `JetBrains checks` | On macOS and Linux, each on arm64 and x64: the unit tests, and the JetBrains journeys with one ZIP for all four in IntelliJ IDEA 2025.2.4 and 2026.3.2; on `linux-x64` also JetBrains' Plugin Verifier for both |
| CI acceptance, the shadow workflow | The bound cases of `ci/cases.json` for the products a change affects, on Linux x64, in VS Code 1.105.1, the oldest supported |
| CI, `Extension Remote SSH` | `ssh-connect` on Linux x64 |
| A developer's computer | Any part; `test:remote` from macOS or Linux to SSH hosts on Linux, macOS or Windows, and to a container |
| By hand | A WSL window; installing from the Marketplace; the look (below); real CLIs, and the editors Antigravity, Devin, Grok Build, Kiro and Qoder with their chats, by the owner |

A combination nobody ran is recorded as not run, never as passed. Presentation combinations are sampled pairwise;
each boundary a journey names runs directly.

### The look

A visible change is looked at in an isolated real editor before it is accepted: light, dark, high-contrast and
Solarized themes; panel widths of 180, 260, 420 and 720 pixels; zoom −1, 0 and 2; every language, for words that do
not fit; the keyboard and a screen reader. Screenshots are kept with the editor and build versions. The Chromium tests
of the page add to this look and do not replace it: they cannot show where a picker opens, where the focus goes or
what a remote terminal draws. `scripts/test-agent-icons.mjs` opens a tab for each logo and robot to look at.

### Not done

- No time, memory or input-to-screen measurement of 0.1.6; the picker targets [PICK-14](../spec/pickers.md), [PICK-29](../spec/pickers.md) and [PICK-40](../spec/pickers.md) wait for
  their first measurement on release fixtures.
- No journey with a hundred agents.
- In JetBrains IDEs, no journey on Windows, with Remote Development, over SSH between two computers or through a real
  restart of the IDE.
- No journey with a Guest: Facade Framework's acceptance has it.
- No recorded walkthrough of a new person's first agent, or of the common flows by a VS Code user.

## Reference

### Running a part

From `extension/vscode/`, after `npm run compile` and `npm run bundle`:

```sh
FACADE_IT_ONLY=multi-window VSCODE_EXECUTABLE=/path/to/official/code npm run test:integration
FACADE_IT_ONLY=journeys FACADE_IT_BUILT_IN=claude FACADE_IT_GREP="Stop Agent" npm run test:integration
FACADE_IT_ONLY=cutover-live FACADE_IT_RELEASED=/abs/0.1.5-pair FACADE_IT_CURRENT=/abs/candidate-pair npm run test:integration
FACADE_IT_SSH_CONFIG=/abs/ssh_config FACADE_IT_SSH_HOST=devbox FACADE_IT_REMOTE_EXTENSION=/abs/remote/extension FACADE_IT_ONLY=ssh npm run test:remote
```

A pair's folder holds exactly two VSIX files, the Window Component and the workspace extension. Give the runner
absolute paths, and record the builds and the packages' hashes with the result.

### The case catalog

`ci/cases.json` lists the acceptance cases of both products, and [ci-acceptance.md](../../process/ci-acceptance.md)
shows them, generated from it; the policy is in [CI](../../process/ci.md). A Facade Extension case has an `id`
(`extension/<group>/<name>`), the `assertion` it proves, its `stage` (`pr`, `release` or `native`), the `existing_tests`
that touch it, and, once bound, its `test`:

| `runner` | Bound by | Runs |
| --- | --- | --- |
| `extension-unit` | `target`, a unit test file, and `name`, the test's full title | That test |
| `extension-editor` | `journey`, the part; `built_in`; `implementation`; `name`, the full title of an in-editor test, or the part's name for a part that drives editors itself | The part, with `FACADE_IT_EXPECT_TESTS` or `FACADE_IT_EXPECT_DRIVER`, which fail it unless exactly that passed |
| `extension-release` | `target` and `name`, such as `release-script-fixtures` | The release tools' tests |
| `extension-ssh` | `target` and `name`, such as `ssh-connect` | `ci/check_remote_editor.sh` |

The groups: `p0`, the journeys that carry a person's work and published promises ([P0 acceptance](../../process/ci.md#p0-acceptance));
`vscode-framework`, the commands; `webview-framework`, the host's and the page's messages; `window-component-framework`,
the window commands and terminal registration; `mcp-framework`, Facade Framework's tools seen from a journey;
`configuration-framework`, the settings file's entries; `legacy-cutover`, the requests to the 0.1.5 supervisor.

Run from the repository's root:

```sh
python3 -B ci/acceptance.py catalog
python3 -B ci/acceptance.py table | diff -u docs/process/ci-acceptance.md -
```

A test whose title changes changes its case's `name` in the same commit, and the table is generated again.

### Recording a result

- **The build.** The source revision, each package file and its hash, and the Facade Framework build the package
  carries.
- **Where.** The system and architecture, the VS Code version, local, SSH, WSL or container, and the isolated folders.
- **What.** The part or test, the command and its inputs, and the CLI and its version where it was real.
- **The result.** Pass; fail with the first observed result; blocked with its reason; or not run. Logs, screenshots for
  a visual or focus claim, and the limits of what ran.

Results stay with the tested build or its handoff, never in these pages. CI keeps the editor logs of each target
(`editor-tests-<target>-framework`), the upgrade parts' logs (`published-cutover-linux-x64`) and the installed
candidate's evidence.

### How to add a journey

1. Put the check in the part that already crosses its path rather than in a new part.
2. Write an in-editor test (`*.it.ts`) where the window stays open; a driver beside the extension (`*Driver.ts`) where
   the window reloads, closes or becomes a workspace.
3. Make it observable: the fake CLI's record, a Facade Framework read, the panel's state.
4. Title it with the ID of the rule it checks and add that rule to the part's row above. Where it accepts a case of
   `ci/cases.json`, bind it there and generate the table again.
5. Run the part alone, then the default run; record the result as above.

### Inconsistencies and open questions

- **Two names of 0.1.5.** `expiry` runs the `lifetime` part, as 0.1.6 has no grace to expire; `ssh-ssh`, `ssh-local`
  and `hosts` run nothing against 0.1.6, and `local-ssh` runs only the local window's journeys there.
- **Crossed case names.** The P0 case `extension/p0/activation-shell/activation-failure` is bound to the part
  `incompatible-activation`, and `extension/p0/activation-shell/startup-failure` to the part `activation-failure`.
- **A bound kept from 0.1.5.** `conversion` fails when a reload takes more than 45 seconds to show its agents, a bound
  derived from 0.1.5's 90 seconds of grace; it logs each time and nothing records it.
- **Cases without a binding.** `extension/p0/remote-host/ssh-reconnect` and `extension/p0/release/signed-artifacts`
  are bound to no check.
