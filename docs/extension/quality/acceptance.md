# Acceptance

Use isolated editors with the packaged clients, real Framework programs and fake CLIs. Follow the
[VS Code](#journeys) or [JetBrains](#jetbrains-journeys) journey for the change.
See [testing](testing.md) for automated checks and [performance](performance.md) for panel load.
[Live CLI acceptance](../../framework/quality/testing.md#live-acceptance) belongs to Framework.

## Principles

1. **Three claims, kept apart.** The spec is complete when every decision is in its owning rule and every reference
   resolves; the code is complete when it does what the rules say, with tests; the product is accepted when the
   journeys pass in real editors on the supported combinations, with evidence. A type check, a mock or a journey with
   fake CLIs proves only what it ran.
2. **Everyday paths first.** Starting, opening, stopping and resuming agents, Pins across a reload and a close, two
   windows of one workspace, a remote window and the upgrade come first; an edge case gets a journey only once it has
   shown up (ENG-1).
3. **A result certifies its own build.** A result of another build, of the code before a merge or of part of a suite
   certifies nothing else; a queued or unfinished pull-request check is not a pass; a failed or interrupted attempt is
   kept as it is, never counted as a pass.
4. **Fakes prove the extension's side.** A journey with a fake CLI tests Facade Extension and Facade
   Framework together. Framework checks the behavior of the real CLI separately.
5. **Isolated.** Every editor a journey starts is the official VS Code with its own profile, a temporary Facade home
   and fake CLIs (DEV-24 to DEV-30); the owner checks other
   editors built on VS Code by hand. Real CLIs run only by the owner, in isolated state
   (ENG-24); nobody uses the owner's windows or agents
   (ENG-23).

## Journeys

With `FACADE_IT_ONLY` unset, `npm run test:integration` runs the parts marked *default*. Select other parts
by name using the [integration suite inputs](testing.md#integration-suite-inputs). Each part starts its own
editors with a separate Facade home.

| Part (`FACADE_IT_ONLY`) | Default | What it does | Rules it checks |
| --- | --- | --- | --- |
| `journeys` | yes | For each built-in CLI in the integration fixtures: New Agent starts the preselected CLI, its card and tab appear and it runs in the folder; Stop Agent ends that agent alone; typed text reaches the CLI unchanged; a split of an agent's tab becomes an ordinary terminal; the page follows VS Code's Modern UI setting; Resume Agent restores the exact session and its Pin follows the tab's mark both ways; Pin and Unpin in the card menu; Auto, the empty filtered page and Go to Agent. With its Facade Framework tools, the agent starts two helpers that show in its creator's workspace and sends messages | PICK-11, PICK-15, PICK-18, PICK-21, PICK-30, PICK-39, PICK-41 to PICK-45, AGENT-2, AGENT-4, AGENT-6, AGENT-12, AGENT-17, VIEW-6, VIEW-9, VIEW-12, VIEW-65, TAB-1, TAB-10, TAB-15, TAB-26; Facade Framework's MSG-21, MSG-34 |
| `custom` | yes | A custom program, with every built-in turned off, starts exactly as configured | PICK-18, AGENT-4; START-24 |
| `cross` | yes | An agent in one window starts a helper in another window's folder on this computer; the helper shows in its creator's workspace | AGENT-2, PICK-11 |
| `conversion` | yes | With Keep all agents running selected, Pin and Unpin survive real reloads for each built-in, the first built-in's beside twenty other agents; a folder window that becomes a multi-root workspace keeps its agent running in one tab, and, as the new workspace starts a roster of its own, the journey pins it there again | AGENT-21, AGENT-23, TAB-36, WIN-21, DATA-2 |
| `reopen` | yes | With Keep all agents running selected, closing and reopening the window retains the Pin, the session, the process and one tab; then the `lifetime` part | AGENT-24, AGENT-21, TAB-36, WIN-21 |
| `framework` | yes | The window runs on the Facade Framework of its Facade home; its terminal gets `FACADE_HOME` and the auto-install switch, no PATH, and its `facade list` shows the editor's agent; a stop from the command line and a crash keep the Pin, Resume Agent brings the agent back pinned, the person's Stop removes the Pin; a program asking its terminal's colors is told the theme's | WIN-1, WIN-4, WIN-10, TAB-20, TAB-39, AGENT-6, AGENT-13, AGENT-14, AGENT-21, PICK-39 |
| `lifetime` | yes | With Keep all agents running selected, the same process survives reload, close, reopen and daemon replacement; the reload after the agents watch lost its updates; the saved Pin restored at the end. `expiry` runs the same part | WIN-20, WIN-12, WIN-21, AGENT-23; LIFE-41 |
| `multi-window` | yes | Closing real local editor windows exercises all four close policies against workspace members and command-line agents inside and outside the workspace. Two windows reach the same agent and open their own views of it; the Window Component owns its window's session; both windows' Pins restore one stopped agent once, with its session; the person's Stop clears the cards, tabs and Pin and keeps the record; each window keeps its own filter | AGENT-1, AGENT-13, AGENT-17, AGENT-23, PICK-12, TAB-1, TAB-20, WIN-31, DATA-4 |
| `shell-handoff` | yes | The same Shell process and worktree appear in the editor and survive the first close under the default policy. With Keep all agents running selected, the pinned process survives both windows closing until Shell stops it. Reopening restores the Pin once. Removing the record drops the Pin. The journey also checks Open Settings and Edit in facade.json. | VIEW-9, TAB-1, TAB-20, TAB-26, AGENT-17, AGENT-23, AGENT-30, CMD-10, CMD-11 |
| `shared-attach` | with `FACADE_IT_FAKECLI` | Shell and VS Code share one agent's terminal, its grid and its input; with `FACADE_IT_ATTACH_UPGRADE`, a newer compatible Facade Framework takes over and the open tab recovers | TAB-20, WIN-14; ARCH-20 |
| `missing-session-unpin` | no | On a real reopen, a Pin whose session the CLI deleted is removed with a notice, and an agent the person stopped is not started again | AGENT-13, AGENT-29 |
| `activation-failure` | no | The bundled program path points to a folder. The notification reports a startup failure and no agent starts | WIN-15, WIN-17, VIEW-8 |
| `incompatible-activation` | no | Facade Framework answers `hello` with no common version: the panel and New Agent refuse, and no agent and no store are made | CALL-3, WIN-16 |
| `remote-worktree` | no, Linux x64 | Shell starts an agent in a new worktree on a machine reached over SSH; a real VS Code window shows it and opens its terminal | VIEW-9, TAB-20; LIFE-34 |
| `pins` | no | With Keep all agents running selected, pinned and unpinned agents stay in two groups across three reloads: the pinned tabs alone come back, in the Pins' order, each marked before the next, the last in front with the selection on it; each way a person changes a Pin keeps card and tab agreeing | TAB-26, TAB-36, AGENT-17, VIEW-41 |
| `probe` | no | With Keep all agents running selected, observe keys typed while a pin mark borrows the focus, and covered tabs that cannot be brought back, with keyboard events sent through the editor's DevTools Protocol | TAB-15, TAB-26, TAB-36 |
| `cutover-exited`, `cutover-live`, `cutover-uncertain`, `cutover-two-windows`, `cutover-prior-owner`, `cutover-separate-workspaces` | no | The published 0.1.5 pair and the candidate pair in one profile: see [the upgrade](#the-previous-build) | WIN-22, AGENT-31, DATA-9 |
| `upgrade-pair`, `update` | no | `cutover-exited` and `cutover-live`, as their acceptance cases name them | WIN-22 |
| `install-pair` | no | The candidate's two packages installed into an empty profile; activation from that install, the Window Component's identity, and one New Agent that starts one agent | WIN-1, WIN-32, PICK-21, DEV-11 |
| `real-lifecycle` | no | `conversion` and `reopen` with a real CLI, in signed-in temporary state, run by the owner | AGENT-21, AGENT-24, WIN-21, DEV-31 |

`npm run test:remote` runs these scenarios, each on every host given:

| Scenario | What it does | Rules it checks |
| --- | --- | --- |
| `ssh` | The journeys of one window, in a Remote-SSH window | EXT-6 and the `journeys` rules |
| `local-ssh` | The local window's journeys, beside a container host | The `journeys` rules |
| `ssh-lifetime` | With Keep all agents running selected, an agent keeps its process and screen through the Remote-SSH window's reload, close and reopen | WIN-21, EXT-6 |
| `ssh-multi-window` | Two Remote-SSH windows share one Facade home on the host | AGENT-1, AGENT-23, EXT-6 |
| `ssh-network` | Two Remote-SSH windows attach to one agent of this computer over an explicit SSH connection | TAB-20 |
| `ssh-connect` | The workflow `Extension Remote SSH`, through `ci/check_remote_editor.sh`: ownership in an actual Remote-SSH workspace, with pinned editor, server and extensions | EXT-6, WIN-31 |

`ssh-lifetime`, `ssh-multi-window`, `ssh-network` and `ssh-connect` need a Linux or macOS SSH host. `ssh-ssh`,
`ssh-local` and `hosts` run only against a 0.1.5 build.

## JetBrains journeys

`./gradlew ideTest` in `extension/jetbrain/` installs the packaged plugin in IntelliJ IDEA and runs these parts, each in
an IDE, a project and a Facade home of its own. Every part also checks that the IDE logged no internal error of the
plugin (JB-40).

| Part (`FACADE_IT_ONLY`) | What it does | Rules it checks |
| --- | --- | --- |
| `local` | Opens a project without showing the panel and starts an agent in the IDE's environment. Its tab shares the terminal's size with other views, keeps the history through changes of height, is found in any split or window, and follows the agent again after the service was lost. A crash gives one notice with its code and output. After quitting, only an agent of another folder still runs. A second IDE brings two Pins back, one with a session and one without. It verifies that the IDE associates facade.json with its schema, opens the file from Settings and cancels a prompt to apply changes made on another page. It closes the project with the default setting and with the option to keep all agents running, during a start and just before reopening, and gets the event that the IDE sends before a restart | JB-14, JB-25, JB-30 to JB-35, JB-41 |
| `remote` | Adds a second Facade home as another machine through **Add Machine** in a tab, with a stand-in for OpenSSH. An agent there opens its tab without this computer's environment, and the tab follows it again after a short and a long loss. The removed machine is no longer saved | JB-28, JB-33 |
| `interaction` | Opens commands directly and uses synthetic key and mouse events to exercise the controls. It starts an agent in a new worktree from **New Agent** and goes back level by level with Escape. Replacing **Filter Agents** or clicking outside discards the draft. Closing the details returns to the same row. Enter in the question before a removal keeps the machine. Cancelled settings change nothing | JB-82, JB-102, JB-117, JB-126 to JB-128 |
| `upgrade` | The service of the published Facade Framework 0.1.1 runs an agent. The plugin upgrades the service, and the agent keeps running and opens in a tab beside a new one. Quitting leaves the older agent running | JB-30 |

## The previous build

A workspace upgrades from the published 0.1.5 by itself (WIN-22), and a window keeps its cards and tabs while a newer
Facade Framework takes over (WIN-14; LIFE-43). Both are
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
  of a higher version: Facade Framework takes over (LIFE-43,
  ARCH-20) and the open tab recovers (WIN-14). Facade
  Framework's own build pairs are its
  [compatibility checks](../../framework/engineering.md#compatibility-checks).
- **A refused version.** `incompatible-activation`: a `hello` with no common version leaves the window without agents
  and the home untouched (CALL-3).

## Failure surfaces

A failure is accepted where it happens, on the platform and in the state that make it:

| Surface | Rule | Where it is checked |
| --- | --- | --- |
| Windows startup errors | WIN-17 | Simulate native codes 225 and 226, a missing program and ordinary access failures. Check the block message, Learn More and an unusable program path in `activation-failure`. |
| A failed start's words | WIN-15 | Activation unit tests, `activation-failure` and `incompatible-activation` |
| Lost agent updates | WIN-20 | `lifetime`: a reload after the agents watch lost its updates |
| Install 'facade' Command in PATH | TAB-42 | Simulate PATH and its writer |
| The upgrade from 0.1.5 | WIN-22 | The six `cutover-*` parts with the published 0.1.5 packages |

## Platforms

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

## The look

A visible change is looked at in an isolated real editor before it is accepted: light, dark, high-contrast and
Solarized themes; panel widths of 180, 260, 420 and 720 pixels; zoom −1, 0 and 2; every language, for words that do
not fit; the keyboard and a screen reader. Screenshots are kept with the editor and build versions. The Chromium tests
of the page add to this look and do not replace it: they cannot show where a picker opens, where the focus goes or
what a remote terminal draws. `scripts/test-agent-icons.mjs` opens a tab for each logo and robot to look at.

## Not done

- No time, memory or input-to-screen measurement of 0.1.6; the picker targets PICK-14, PICK-29 and PICK-40 wait for
  their first measurement on release fixtures.
- No journey with a hundred agents.
- In JetBrains IDEs, no journey on Windows, with Remote Development, over SSH between two computers or through a real
  restart of the IDE.
- No journey with a Guest: Facade Framework's acceptance has it.
- No recorded walkthrough of a new person's first agent, or of the common flows by a VS Code user.

## Running a part

From `extension/vscode/`, after `npm run compile` and `npm run bundle`:

```sh
FACADE_IT_ONLY=multi-window VSCODE_EXECUTABLE=/path/to/official/code npm run test:integration
FACADE_IT_ONLY=journeys FACADE_IT_BUILT_IN=claude FACADE_IT_GREP="Stop Agent" npm run test:integration
FACADE_IT_ONLY=cutover-live FACADE_IT_RELEASED=/abs/0.1.5-pair FACADE_IT_CURRENT=/abs/candidate-pair npm run test:integration
FACADE_IT_SSH_CONFIG=/abs/ssh_config FACADE_IT_SSH_HOST=devbox FACADE_IT_REMOTE_EXTENSION=/abs/remote/extension FACADE_IT_ONLY=ssh npm run test:remote
```

A pair's folder holds exactly two VSIX files, the Window Component and the workspace extension. Give the runner
absolute paths, and record the builds and the packages' hashes with the result.

## The case catalog

`ci/cases.json` defines both products' cases. The [generated table](../../process/ci-acceptance.md)
lists them. Each Extension case has an `id` (`extension/<group>/<name>`), the `assertion` it proves,
its `stage` (`pr`, `release` or `native`), the `existing_tests` that touch it and, once bound, its `test`.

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

## Recording a result

- **The build.** The source revision, each package file and its hash, and the Facade Framework build the package
  carries.
- **Where.** The system and architecture, the VS Code version, local, SSH, WSL or container, and the isolated folders.
- **What.** The part or test, the command and its inputs, and the CLI and its version where it was real.
- **The result.** Pass; fail with the first observed result; blocked with its reason; or not run. Logs, screenshots for
  a visual or focus claim, and the limits of what ran.

Results stay with the tested build or its handoff, never in these pages. CI keeps the editor logs of each target
(`editor-tests-<target>-framework`), the upgrade parts' logs (`published-cutover-linux-x64`) and the installed
candidate's evidence.

## How to add a journey

1. Put the check in the part that already crosses its path rather than in a new part.
2. Write an in-editor test (`*.it.ts`) where the window stays open; a driver beside the extension (`*Driver.ts`) where
   the window reloads, closes or becomes a workspace.
3. Make it observable: the fake CLI's record, a Facade Framework read, the panel's state.
4. Title it with the ID of the rule it checks and add that rule to the part's row above. Where it accepts a case of
   `ci/cases.json`, bind it there and generate the table again.
5. Run the part alone, then the default run; record the result as above.

## Inconsistencies and open questions

- **Two names of 0.1.5.** `expiry` runs the `lifetime` part, as 0.1.6 has no grace to expire; `ssh-ssh`, `ssh-local`
  and `hosts` run nothing against 0.1.6, and `local-ssh` runs only the local window's journeys there.
- **Crossed case names.** The P0 case `extension/p0/activation-shell/activation-failure` is bound to the part
  `incompatible-activation`, and `extension/p0/activation-shell/startup-failure` to the part `activation-failure`.
- **A bound kept from 0.1.5.** `conversion` fails when a reload takes more than 45 seconds to show its agents, a bound
  derived from 0.1.5's 90 seconds of grace; it logs each time and nothing records it.
- **Cases without a binding.** `extension/p0/remote-host/ssh-reconnect` and `extension/p0/release/signed-artifacts`
  are bound to no check.
- **SSH recovery.** After a real carrier drop, SSH recovered but the official workbench
  failed to reconnect. A passing `ssh-reconnect` run must restore that workbench session,
  retain the remote agent's identity and window ownership, and settle an in-flight
  message exactly once.
