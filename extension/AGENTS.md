# Facade Extension

Facade Extension connects VS Code and JetBrains IDEs to Facade Framework.
The repository-wide rules are in [../AGENTS.md](../AGENTS.md).

## JetBrains

For either editor, read the [common design](../docs/extension/spec/design.md). For `jetbrain/`, read the
[plugin rules](../docs/extension/spec/jetbrains.md), [build guide](jetbrain/README.md) and
[review guide](jetbrain/DESIGN.md). In `jetbrain/`, with JDK 21 and Node 24, run `./gradlew test checkPackage`, then
`./gradlew ideTest`.
Run the shared Filter cases on both clients when they change. The VS Code API, Window Component and npm
commands below apply to `vscode/`. Use an isolated IntelliJ profile and a temporary Facade home with fake
CLIs for JetBrains trials. `ideTest` also gives the IDE a temporary `HOME`. Its login shell then finds the fake
programs first, and removing a machine cannot change the person's `~/.ssh`. Section 4 keeps `HOME` for VS Code
because Remote-SSH reads `~/.ssh`. Do not open the owner's live editor or project.

## 1 Start here

1. Read [Facade Code](../docs/product.md) for the product and its VS Code entry point, then the extension's
   [documentation](../docs/extension/README.md), which starts with the [overview](../docs/extension/spec/overview.md)
   and the [glossary](../docs/extension/glossary.md).
2. Read the spec page of the part you change and the interfaces it touches, then the
   [architecture](../docs/extension/islands/architecture.md) and the page of each island you change.
3. Before implementation or testing, read [engineering](../docs/extension/islands/engineering.md) and
   [testing](../docs/extension/quality/testing.md). Respect the already dirty working tree.
4. Follow the current user instructions for assignments, model choices, pauses and authorization. Documentation
   cleanup does not resume a paused implementation task.

## 2 The specification

**[Facade Code](../docs/product.md) defines the product.** The extension's documents in `../docs/extension/` say what it
does (`spec/`), how it is built (`islands/`) and how it is proven (`quality/`), in Facade Framework's format; where the
two products share a concept they link to `../docs/framework/`. Each page says what the code does: where code and a
rule disagree, the page names the difference under Inconsistencies and open questions, and the owner decides which
changes. The [README](../docs/extension/README.md) lists every document and its rule ID prefix.

## 3 Write and change a rule

- Every rule has one owning page and an ID, a prefix and a number such as `VIEW-12`; other pages cite the ID. A
  released ID is never reused.
- Pages follow [Writing these documents](../docs/extension/README.md#writing-these-documents): a Guide for people and a
  Reference for AI agents, each rule there in EARS form with RFC 2119 keywords, its implementation, its test and its
  status.
- Separate the target from evidence: “not run,” “historical claim,” “failed” and “passed” have different meanings.
  Never make a document match a code defect just to call the work complete.
- For Framework integration, start with the [window](../docs/extension/spec/window.md) and the
  [Facade Framework interface](../docs/extension/spec/interfaces/framework.md). Read the
  [Framework compatibility review](../docs/framework/islands/engineering.md#compatibility-contracts) before changing API
  use or the saved workspace roster, Pins or identity, which [storage](../docs/extension/spec/interfaces/storage.md)
  lists. [The previous build](../docs/extension/quality/acceptance.md#the-previous-build) names the required prior-build
  inputs.
- Record the change, implementation and verification under its target version in the
  [Extension change register](../docs/extension/changes/README.md).
- Amend the owning rule first, with its reason where it helps, then the pages that cite it, then implement. Keep
  rule pages focused on current behavior. Code comments, test titles and commit messages cite rules by ID,
  and `python3 -B -m unittest discover -s ci` checks that each cited ID is defined.
  Preserve the owner's decisions. Never weaken a requirement to hide an implementation gap.

## 4 Engineering safeguards

The full rules are in [engineering](../docs/extension/islands/engineering.md). In particular:

- Preserve unrelated edits; no reset/clean, staging, commits, push, publishing or release without an owner request.
- Never drive/reload/close the owner's existing editor windows/agents as tests. Every test editor has isolated temporary
  `--user-data-dir` and `--extensions-dir`; even version probes must not launch the owner's editor profile.
- Tests point `FACADE_HOME` at a temporary Facade home. The extension keeps its data in its `extension`
  subfolder (`~/.facade/extension` by default), beside the Facade Code IDE's own data. Do not override `HOME` for a VS Code
  process.
- Run a real CLI only when asked, and only in isolated state (ENG-24, DEV-31).
  Task-specific agent authorization does not permit changes to global credentials/settings.
- Run meaningful regression tests and required milestone gates. Docs-only edits run the documentation check
  (`python3 -B ../../ci/check_docs.py`), not code suites.
- Native/remote support and true window-lifetime/draft detection require evidence. Do not equate a build with a working product.

## 5 Build and test

Use Node 24 (`../.nvmrc`). Run every command inside `extension/vscode/`:

```sh
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration
```

`npm run test:package` checks the VSIX `npm run package` made. The integration suite runs the official VS Code with
its own profile, a temporary Facade home, and fake CLIs only. Set `FACADE_IT_ONLY` to `journeys`, `cross`,
`conversion`, `reopen`, `expiry`, `pins`, or `probe` to run one part of it. `FACADE_IT_KEEP=1` keeps the run's
temporary files. Linux runs the suite under `xvfb-run -a`. Windows runs it in the desktop session.

`npm run test:remote` runs the journeys over Remote-SSH to a host: `FACADE_IT_SSH_CONFIG` and `FACADE_IT_SSH_HOST` name
it, and `FACADE_IT_REMOTE_EXTENSION` the extension's folder there, built with `npm run compile`, `npm run bundle` and
`node scripts/build-it.mjs`. `FACADE_IT_CONTAINER`, an image with Node, Git and a user `node` such as `node:24`, runs
them on Linux in a container of the local Docker too, its windows attached as Dev Containers attaches. The run's root
is one path on every computer, under `/tmp` unless `FACADE_IT_REMOTE_ROOT` names another, such as `/var/tmp`.
`FACADE_IT_ONLY=ssh`, `ssh-ssh`, `local-ssh` or `ssh-local` runs one scenario.

For packaged cutover, set `FACADE_IT_RELEASED` to the digest-verified published 0.1.5 pair and
`FACADE_IT_CURRENT` to the matching 0.1.6 candidate pair. Use the cutover selectors in
[the previous build](../docs/extension/quality/acceptance.md#the-previous-build).

`FACADE_IT_ONLY=real-lifecycle npm run test:integration` uses a signed-in temporary CLI state and may use account quota.
`FACADE_IT_REAL` names the built-in and `FACADE_IT_REAL_PATH` its executable. For Claude Code,
`FACADE_IT_CLAUDE_CONFIG` names its temporary state. The runner validates all state paths before opening the editor.

## 6 Other files

`vscode/README.md` introduces the extension, and `vscode/GUIDE.md` explains how to use it and honestly states its status. Both
follow the specification and are not a second specification. Specifications are English; conversation with the
owner is Chinese.
