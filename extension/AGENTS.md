# Facade Extension

Facade Extension connects VS Code and JetBrains IDEs to Facade Framework.
The repository-wide rules are in [../AGENTS.md](../AGENTS.md).

For a panel change, open the [VS Code panel rules](../docs/extension/spec/vscode/panel.md) or the
[JetBrains plugin rules](../docs/extension/spec/jetbrains/rules.md). Use [editor design](../docs/extension/spec/design.md)
for interactions the two clients share and [architecture](../docs/extension/architecture.md) when a change crosses an island boundary.

## JetBrains

Use the [build guide](jetbrain/README.md#build-and-check) for setup and the [review guide](jetbrain/DESIGN.md)
for visual checks. In `jetbrain/`, with JDK 21 and Node 24, run `./gradlew test checkPackage`, then `./gradlew ideTest`.
Run the shared Filter cases on both clients when they change. The VS Code API, Window Component and npm
commands below apply to `vscode/`. Use an isolated IntelliJ profile and a temporary Facade home with fake
CLIs for JetBrains trials. `ideTest` also gives the IDE a temporary `HOME`. Its login shell then finds the fake
programs first, and removing a machine cannot change the person's `~/.ssh`. Keep `HOME` for VS Code
because Remote-SSH reads `~/.ssh`. Do not open the owner's live editor or project.

## 1 Start here

1. Open the affected rule. If you need its location, use the [client index](../docs/extension/README.md).
   Check [product scope](../docs/product.md) when you need to decide which product handles the task.
2. For VS Code, check the [API contract](../docs/extension/spec/interfaces/framework.md) for Framework calls
   and [storage](../docs/extension/spec/interfaces/storage.md) for saved data. For JetBrains, check the
   applicable JB rule and [package responsibilities](../docs/extension/islands/jetbrains.md).
3. Choose checks from [testing](../docs/extension/quality/testing.md). Preserve unrelated edits.
4. Follow the current user instructions for assignments, model choices, pauses and authorization. Documentation
   cleanup does not resume a paused implementation task.

If code and a rule disagree, record the discrepancy under Inconsistencies and open questions.
The owner decides whether to change the code or the rule.

## 2 Write and change a rule

- Every rule has one owning page and an ID, a prefix and a number such as `VIEW-12`; other pages cite the ID. A
  released ID is never reused.
- Use [Writing these documents](../docs/extension/README.md#writing-these-documents).
  A rename inside a module or a new test for existing behavior requires no handwritten documentation change.
- Separate the target from evidence: “not run,” “historical claim,” “failed” and “passed” have different meanings.
  Never make a document match a code defect just to call the work complete.
- For VS Code window integration, check [window behavior](../docs/extension/spec/vscode/window.md).
  Review [compatibility](../docs/framework/engineering.md#compatibility-contracts) before changing
  API use, the saved roster, Pins or workspace identity. Test with
  [the previous build](../docs/extension/quality/acceptance.md#the-previous-build).
- Before changing behavior, update its rule. For a release item, record the outcome and decisions
  in the [change register](../docs/extension/changes/README.md). Keep evidence and test output in the PR.
- Cite IDs in code comments, tests and commits. Check citations using the repository checks and the
  plugin tests. Preserve the owner's decisions. Never weaken a requirement to hide an implementation gap.

## 3 Engineering safeguards

The full rules are in [engineering](../docs/extension/engineering.md). In particular:

- Preserve unrelated edits; no reset/clean, staging, commits, push, publishing or release without an owner request.
- Never drive/reload/close the owner's existing editor windows/agents as tests. Every test editor has isolated temporary
  `--user-data-dir` and `--extensions-dir`; even version probes must not launch the owner's editor profile.
- Tests point `FACADE_HOME` at a temporary Facade home. The extension keeps its data in its `extension`
  subfolder (`~/.facade/extension` by default), beside the Facade Code IDE's own data. Do not override `HOME` for a VS Code
  process.
- Follow the [repository safety rules](../AGENTS.md#working-safely) before any real CLI run
  (ENG-24, DEV-31). An approved run does not authorize changes to global credentials or settings.

## 4 What counts as evidence

Run the regression tests and milestone checks for the change. Use the
[repository checks](../AGENTS.md#checks-a-change-needs) for documentation. A build cannot prove
native or remote behavior, window lifetime or draft detection.

## 5 Build and test

For VS Code, use Node 24 in `extension/vscode/`. Follow the [commands](../docs/extension/quality/testing.md#commands)
in order. Check the VSIX produced by the package step. Use the official editor with an isolated
profile and test CLIs. For a subset, see [integration inputs](../docs/extension/quality/testing.md#integration-suite-inputs).

For [remote tests](../docs/extension/quality/testing.md#remote-suite-inputs), build on the remote
host too. Use the same absolute path for the run folder on every computer.

For packaged upgrades, compare the digest-verified
previous build with the candidate pair.

The optional `real-lifecycle` check uses signed-in temporary CLI state and can spend model
credits. Get approval first. The runner checks the state paths before opening an editor.

## 6 Other files

`vscode/README.md` introduces the extension, and `vscode/GUIDE.md` explains how to use it and honestly states its status. Both
follow the specification and are not a second specification. Specifications are English; conversation with the
owner is Chinese.
