# Testing

## Guide

How Facade Extension's code is checked before it lands: the test layers, what each one proves, the standards every
test keeps, and the commands that run them. How a candidate is accepted in real editors is in
[acceptance](acceptance.md); the working rules, the required checks among them, are in
[engineering](../islands/engineering.md); Facade Framework's own tests are in its [testing](../../framework/quality/testing.md).

```mermaid
flowchart LR
    U["unit tests, island and layer checks,<br/>translations: npm test"] --> K["package checks:<br/>npm run test:package"]
    C["the panel's page<br/>in headless Chromium"] --> K
    K --> I["integration suite: isolated VS Code,<br/>Facade Framework's programs, fake CLIs"]
    I --> G["CI: six native targets"]
    G --> A["acceptance<br/>quality/acceptance.md"]
```

### JetBrains

The [plugin](../../../extension/jetbrain/README.md#build-and-check) is tested in the same layers with its own tools, by
Gradle with JDK 21 and Node 24. The standards below hold for it too.

| Layer | What it proves | Where, in `extension/jetbrain/` | When it runs |
| --- | --- | --- | --- |
| Unit tests | One package's logic at its own interface, and what its Swing controls draw and answer, without a window | `src/test/kotlin/` | `./gradlew test`; CI on four targets |
| Facade Framework | The plugin's calls against the real programs, with a fake CLI in a temporary Facade home | `FrameworkTest.kt` | `./gradlew test` |
| Island check | Every file has an owner and uses only what `islands.json` lists, without cycles or unreachable production files (JB-21) | `IslandsTest.kt`, from the compiled classes | `./gradlew test` |
| Translations | Every text in every language (DEV-18) | `WordsTest.kt` | `./gradlew test` |
| Rules | The plugin cites defined rules, JB IDs are unique, and the source files and automated checks named by JB rules exist (JB-21) | `RulesTest.kt` | `./gradlew test` |
| Package check | What the ZIP holds: programs, build identity, descriptor, change notes, icons, licenses and no test code (JB-22, JB-42, JB-44) | `check-package.mjs` | `./gradlew checkPackage`; CI for all four targets in one ZIP |
| Compatibility | Every platform class, method and plugin that the ZIP uses exists in build 252 and in the newest IDE, and none is internal API (JB-40) | `build.gradle.kts` | `./gradlew verifyPlugin`, before a release; CI on Linux x64 |
| IDE journeys | The installed ZIP in a real IDE, with the real Facade Framework and a fake CLI (JB-43) | `src/ideTest/`, `ide-test.mjs` | `./gradlew ideTest`; CI on four targets |
| The panel at scale | What 50 to 300 agents cost the IDE ([performance](performance.md#jetbrains)) | `src/ideTest/kotlin/facade/ide/Scale.kt` | `FACADE_IT_ONLY=scale ./gradlew ideTest`, by hand, when the path of the agents watch or the panel changes |

The workflow [JetBrains checks](../../../.github/workflows/jetbrains-check.yml) runs them on macOS and Linux, each on
arm64 and x64. It builds Facade Framework from the same checkout on each target (DEV-10), puts all four builds in one
ZIP, and tries exactly that ZIP in IntelliJ IDEA 2025.2.4 and in the newest version.

`ideTest` installs a second plugin with the journeys beside the packaged one. Each part starts its own IDE with a
profile, a project and a Facade home under `/tmp`, and the runner ends only what the run started. On macOS a sandbox
keeps those IDEs off the network. On Linux they run under `xvfb-run`. What each part does is in
[acceptance](acceptance.md#jetbrains-journeys). `build/ide-test/` keeps the results, and after a failure the IDE's log
and a picture of its window.

| Input | What it does |
| --- | --- |
| `VERIFY_IDEA` | An installed IDE for `ideTest` and `verifyPlugin`, beside IntelliJ IDEA 2025.2.4 |
| `FACADE_IT_ONLY` | One part of `ideTest`: `local`, `remote`, `upgrade`, `interaction` or `scale`. Unset runs all but `scale` |
| `FACADE_IT_KEEP` | Keeps the run's folder for a look afterwards |
| `FACADE_PLUGIN_ZIP` | A ZIP that was packaged before, for `ideTest` and `verifyPlugin` |
| `FACADE_PLUGIN_PROGRAMS` | A folder with one subfolder of programs for each of the four targets, for a ZIP that holds all of them |
| `FACADE_FRAMEWORK_PROGRAMS` | Where the programs come from, as for VS Code (DEV-10) |
| `IDEA_HOME` | Another IDE to build against. Leave it unset before a release, because build 252 is the oldest supported one |

Both clients replay the same [Filter inputs](../../../extension/test/filter.json). A component test cannot prove the
IDE's focus, the handoff between popups or what shows between two frames. Look at those in an isolated IDE and follow
the [visual checks](../../../extension/jetbrain/DESIGN.md). Try a change to the terminal in the oldest and in the newest
IDE, because each has its own version of JediTerm (JB-41).

### Strategy

| Layer | What it proves | Where | When it runs |
| --- | --- | --- | --- |
| Unit tests | One island's logic at its own interface, with the editor, the clock and the disk stood in for | `extension/vscode/src/test/*.test.ts` | `npm test`, after `npm run compile` |
| Island and layer checks | The island map and the layers of [architecture](../islands/architecture.md) ([ISL-1](../islands/architecture.md) to [ISL-11](../islands/architecture.md)) | `islands.test.ts`, `layers.test.ts` | `npm test` |
| Translations | Every text in every language, and the words each language keeps ([DEV-18](../islands/engineering.md) to [DEV-20](../islands/engineering.md)) | `l10n.test.ts`, which runs `scripts/l10n.mjs check` | `npm test`; CI runs the check on its own too |
| The panel in Chromium | The page's real layout, drawing, keys, pointer, focus and motion, in a headless Chrome or Chromium with a throwaway profile | `webview.test.ts` | `npm test`; skipped where no Chrome or Chromium is found |
| Package checks | What the stage and the VSIXs hold: bundles, targets, programs, notices, no test code ([DEV-7](../islands/engineering.md) to [DEV-12](../islands/engineering.md), [ISL-14](../islands/architecture.md), [ISL-15](../islands/architecture.md)) | `scripts/package.test.mjs` | `npm run test:package`, after `npm run package` |
| Release tools | Preparing, verifying, mirroring and publishing, with a disposable release transport | `scripts/release.test.mjs` | When the release tools change; CI on Linux |
| Integration suite | The extension in an isolated official VS Code, with the real Facade Framework programs and fake CLIs, through the editor's own commands and the panel | `src/test/integration/` | `npm run test:integration`; CI on every target |
| Remote suite | The same in Remote-SSH and container windows | `src/test/integration/remote.ts` | `npm run test:remote`, from macOS or Linux; the workflow `Extension Remote SSH` |
| Icons, by eye | Each logo and robot on a terminal tab of an isolated VS Code | `scripts/test-agent-icons.mjs` | By hand, after `npm run package` |
| The panel at scale | What one report costs the extension host and one state the page, from 50 to 300 cards ([performance](performance.md)) | `scripts/panel-scale.mjs` | By hand, after `npm run compile`, when the agents watch's path, the panel model or the page changes |
| Acceptance catalog | Which check binds which acceptance case | `ci/cases.json` | Every pull request; see [acceptance](acceptance.md) |

### Standards

- **Facade Framework's test rules hold here:** no new tests while code is being written
  ([ENG-16](../../framework/islands/engineering.md)); unit tests change with the code, and normal-path and security
  tests pass ([ENG-17](../../framework/islands/engineering.md)); a boundary case stays only for behavior the interface
  still promises ([ENG-18](../../framework/islands/engineering.md)); a failing test is run again alone before anyone
  draws a conclusion ([ENG-22](../../framework/islands/engineering.md)). A fix of a real regression passes the
  [two gates](../../framework/quality/testing.md#two-gates-for-a-real-regression-fix).
- **A test of removed behavior.** It changes its expectation to what the rules now say; it is never a reason to bring
  the behavior back.
- **Isolation.** Every unit-test process has its own temporary Facade home ([DEV-29](../islands/engineering.md)). Every editor a test starts is
  the official VS Code with its own profile, homes and environment ([DEV-24](../islands/engineering.md) to [DEV-26](../islands/engineering.md)), and the integration suite runs
  fake CLIs only ([DEV-30](../islands/engineering.md)). A run ends only its own processes ([DEV-27](../islands/engineering.md)). Nobody tests in the owner's editor, Facade home or
  CLI state ([ENG-23](../../framework/islands/engineering.md)).
- **A test cites the rule it checks.** A test's title, or its suite's, names the behavior and the ID of the behavior
  rule it checks, such as `PICK-9: …`; these quality pages define no rules of their own.
- **Fakes prove the extension's side.** A journey with a fake CLI proves what Facade Extension and Facade Framework do;
  a CLI's own behavior is Facade Framework's to prove, in its [testing](../../framework/quality/testing.md) and
  [acceptance](../../framework/quality/acceptance.md).

### Unit tests

The unit tests run in Node, without an editor. `withModules` loads the compiled code with its outside world supplied:
a stand-in for `vscode`, stand-in connections and files, a test clock. `util.ts` gives temporary folders and replaces a
`fs` function for a failure no disk gives at will.

The Chromium suite builds the page's source twice, as it ships and as the integration build has it, loads it into a
headless Chrome or Chromium (`CHROMIUM_EXECUTABLE`, else where each system installs one) started with a new temporary
profile, and drives it through the DevTools Protocol: it posts the host's messages and reads what the page draws and
sends back.

### The integration suite

`npm run test:integration` builds the suite's own extension ([DEV-8](../islands/engineering.md)), opens a fresh Git repository in an isolated
official VS Code ([DEV-24](../islands/engineering.md), [DEV-25](../islands/engineering.md)) with the Window Component beside it, and runs each part in the run's temporary
folder with a Facade home of its own. Each CLI the suite tests is a fake ([DEV-30](../islands/engineering.md)): a script that records where it
runs and what it was given, installed as the real one is, on Windows as the `.cmd` that npm writes and as Pi's
installer launcher. Some
parts run tests inside the editor (`*.it.ts`); the others drive editors from the outside with a small extension beside
Facade Extension (`*Driver.ts`), because their window reloads, closes or becomes a workspace. Linux runs the suite
under a virtual display, Windows in the signed-in desktop session.

What each part checks, and the rules it checks, is in [acceptance](acceptance.md#journeys).

## Reference

### Commands

Run them from `extension/vscode/` with Node 24; `npm ci` first in a clean checkout.

```sh
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
node --test scripts/release.test.mjs
VSCODE_EXECUTABLE=/path/to/official/code npm run test:integration
```

`npm run package` also builds the stage that the integration build copies; without it, run `npm run bundle` before
`npm run test:integration`. On Linux run the integration suite as `xvfb-run -a npm run test:integration`; on Windows in
the desktop session, setting `$env:VSCODE_EXECUTABLE` in PowerShell. On macOS `VSCODE_EXECUTABLE` defaults to the
standard installation.

To run some unit tests alone, pass Mocha a pattern of their titles: `npm test -- --grep "<words of the title>"`.

### Integration suite inputs

| Variable | What it does |
| --- | --- |
| `VSCODE_EXECUTABLE` | The official VS Code to run ([DEV-24](../islands/engineering.md)) |
| `FACADE_IT_ONLY` | One part of the suite, by the names in [acceptance](acceptance.md#journeys); unset runs the default parts |
| `FACADE_IT_BUILT_IN` | One built-in CLI's journeys and conversion alone, such as `claude` |
| `FACADE_IT_GREP` | A pattern of the in-editor tests to run |
| `FACADE_IT_KEEP` | Keeps the run's temporary folder for a look afterwards |
| `FACADE_IT_RELEASED`, `FACADE_IT_CURRENT` | The folders of the published 0.1.5 pair and of the candidate pair, for the upgrade parts |
| `FACADE_IT_FAKECLI`, `FACADE_IT_ATTACH_UPGRADE` | The test build of Facade Framework's `facade-fakecli` for `shared-attach`, and a newer compatible program to take over |
| `FACADE_IT_PINS_PER_GROUP` | How many agents each group of the `pins` part holds; 6 by default |
| `FACADE_IT_PROBE_OUT`, `FACADE_IT_PROBE_CASES` | Where the focus probe writes its evidence, and the cases it runs |
| `FACADE_IT_REAL`, `FACADE_IT_REAL_PATH`, `FACADE_IT_CLAUDE_CONFIG`, `FACADE_IT_REAL_ENV`, `FACADE_IT_REAL_ARGS`, `FACADE_IT_REAL_ENTRY`, `FACADE_IT_REAL_PASS`, `FACADE_IT_REAL_STATE`, `FACADE_IT_REAL_AGENTS_HOME` | The real CLI of `real-lifecycle` and its temporary state, which the runner checks first ([DEV-31](../islands/engineering.md)) |
| `FACADE_IT_EXPECT_TESTS`, `FACADE_IT_EXPECT_DRIVER` | Exactly the in-editor tests, or the one part, an acceptance case expects to pass; the run fails otherwise |
| `FACADE_IT_IMPLEMENTATION` | `framework`, the only value it takes |

### Remote suite inputs

`npm run test:remote` runs from macOS or Linux, in a run folder that is one path on every computer, under `/tmp`.

| Variable | What it does |
| --- | --- |
| `FACADE_IT_SSH_CONFIG`, `FACADE_IT_SSH_HOST`, `FACADE_IT_REMOTE_EXTENSION` | The SSH configuration file, its hosts (one or two), and this extension's folder on each, built there with `npm ci`, `npm run compile`, `npm run bundle` and `node scripts/build-it.mjs` |
| `FACADE_IT_CONTAINER` | An image with Node, Git and a user `node`, such as `node:24`, for a container of this computer's Docker, attached as Dev Containers attaches |
| `FACADE_IT_REMOTE_ROOT` | Another folder than `/tmp` for the run, the same on every computer |
| `FACADE_IT_ONLY`, `FACADE_IT_KEEP` | One scenario, by the names in [acceptance](acceptance.md#journeys); keep what the run left on every computer |

The scenario `ssh-connect` runs only through `ci/check_remote_editor.sh`, which pins the editor, its server and the
Remote-SSH packages and binds the run to its inputs.

### Where tests live

| What | Where (`extension/vscode/src/test/` unless named) |
| --- | --- |
| Root | `host.activation.test.ts` (a failed start, the Facade home), `windowsSecurity.test.ts`, `host.frameworkStart.test.ts` |
| Facade Framework connection | `frameworkConnection.test.ts` |
| Workspace agents | `host.frameworkWorkspace.test.ts`, `host.frameworkAgentPins.test.ts`, `host.frameworkAgentReports.test.ts`, `host.legacyPinRecovery.test.ts`, `record.workspace.test.ts` |
| Terminal view | `frameworkTerminals.test.ts`, `agentPty.test.ts`, `mouseModes.test.ts`, `displayErases.test.ts`, `mouseReports.test.ts` |
| Launch and locations | `locations.test.ts`, `terminalEnvironment.test.ts`, `installCommand.test.ts`, New Agent in `pickers.test.ts` |
| Panel and pickers | `model.test.ts`, `order.test.ts`, `cardView.test.ts`, `panel.view.test.ts`, `webview.test.ts`, `pickers.test.ts`, `commands.test.ts`, `catalog.test.ts`, `configuration.test.ts`, `entryIcons.test.ts`, `host.human.test.ts` |
| Local Window Component | `record.windowIdentity.test.ts`, `windowTerminals.test.ts`, `ownership.test.ts`, `host.windowComponent.test.ts` |
| Migration adapter | `host.legacyCutover.test.ts`, `legacySupervisor.test.ts` |
| Shared contracts | `base.test.ts`, `base.lines.test.ts` |
| The whole source | `islands.test.ts`, `layers.test.ts`, `l10n.test.ts` |
| The runners themselves | `editors.test.ts`, `probeState.test.ts`, `integrationDrivers.test.ts`, `integration/editors.test.ts` |
| Test helpers | `setup.ts` (the temporary Facade home), `withModules.ts`, `util.ts`, `clock.ts`, `sourceGraph.ts` |
| Integration suite | `integration/`: `run.ts` and `remote.ts`, the runners; `*.it.ts`, in-editor tests; `*Driver.ts`, drivers beside the extension; `extension/test/fakeCli.ts`, the fake CLI; `editors.ts`, `probeState.ts`, the isolation |
| Packaging and release | `extension/vscode/scripts/package.test.mjs`, `extension/vscode/scripts/release.test.mjs`, `extension/vscode/scripts/test-agent-icons.mjs` |
| Measurement | `extension/vscode/scripts/panel-scale.mjs` ([performance](performance.md)) |
| JetBrains plugin | `extension/jetbrain/src/test/kotlin/facade/`, a folder for each package; `src/ideTest/kotlin/facade/ide/`, the journeys: `Suite.kt`, their driver, and `Journeys.kt`; `ide-test.mjs`, their runner |
| CI policy and catalog | `ci/test_*.py`, `ci/cases.json` |

### How to add a test

1. Pick the lowest layer that can see the behavior: a unit test for one island's logic, loaded with `withModules`; the
   Chromium suite for what the page draws and how it answers keys and the pointer; a package test for what a package
   holds; an integration part only for what crosses the editor, Facade Framework and a CLI.
2. Keep a boundary case only for behavior the interface promises ([ENG-18](../../framework/islands/engineering.md)).
3. Make every folder with `tempDir` and every Facade home inside the test's temporary folder; never touch the person's
   home, editor or CLIs ([DEV-29](../islands/engineering.md), [DEV-30](../islands/engineering.md)).
4. Title the test with the ID of the rule it checks and the behavior it proves. An integration test that accepts a case
   of `ci/cases.json` is bound there by its full title (see [acceptance](acceptance.md#the-case-catalog)).
5. Run it alone with `npm test -- --grep`, then `npm test`; for a journey, `FACADE_IT_ONLY=<part>`.
