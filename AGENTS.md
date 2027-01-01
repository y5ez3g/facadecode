# Facade Code

This repository holds Facade Framework and Facade Extension. Each keeps its own code, package manifest
and build. GitHub workflows and repository-wide files stay at the root. Documentation lives under `docs/`.

This file gives coding agents the rules for the whole repository. [extension/AGENTS.md](extension/AGENTS.md)
adds rules for its folder. The instructions closest to the file being changed apply first, and the user's
current instructions take precedence. People start with [CONTRIBUTING.md](CONTRIBUTING.md).

## Where things are

| Product | Code | Built with | Read before changing it |
| --- | --- | --- | --- |
| Facade Framework | `framework/` | Rust | [framework/README.md](framework/README.md), [docs/framework/README.md](docs/framework/README.md), [Framework engineering](docs/framework/islands/engineering.md) |
| Facade Extension | `extension/`: `vscode/` for VS Code, `jetbrain/` for JetBrains IDEs | TypeScript, Node 24; Kotlin, JDK 21 | [extension/AGENTS.md](extension/AGENTS.md), [docs/extension/README.md](docs/extension/README.md), [Extension engineering](docs/extension/islands/engineering.md) |

Before you change one built-in CLI, read [docs/framework/drivers/README.md](docs/framework/drivers/README.md) and
that CLI's page in the same folder.

- For Facade Framework, [framework/islands.json](framework/islands.json) defines each island's responsibilities, its
  permitted dependencies and the names it makes available to each caller. To change a boundary, update that file
  first, then the code and documentation in the same commit (ARCH-21). Only the owner can approve changes to the file
  (REL-27). The [crate index](docs/framework/islands/architecture.md#crate-index) lists each crate's interfaces and
  checks. Use the [Shell interface](docs/framework/spec/interfaces/shell.md) for Shell commands,
  [Framework engineering](docs/framework/islands/engineering.md#tests) for test isolation and cleanup, and the
  [compatibility review](docs/framework/islands/engineering.md#compatibility-contracts) for changes to published APIs
  or stored data. Changes to YOLO, reach, run tokens or SSH keys follow the security page's
  [change guide](docs/framework/spec/security.md#change-guide).
- CI is described in [docs/process/ci.md](docs/process/ci.md), release notes and changelogs in
  [docs/process/release.md](docs/process/release.md).
- Translated repository documents are in `docs/locales/`.

## Commands

Run each product's commands from its folder, and the repository checks from the root. Each table summarizes the page
linked under it, and the page wins where they differ.

### Facade Framework, in `framework/`

`rust-toolchain.toml` pins the Rust toolchain, and `rustup toolchain install` installs it. Windows builds use MSVC.

| Task | Command |
| --- | --- |
| Build | `cargo build` |
| Format | `cargo fmt --check`, then `rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs crates/drivers/src/*/tests/*.rs` for the CLI folders, which `cargo fmt` does not reach |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| Run every test, isolated | `scripts/test-all.sh`; on Windows, `scripts\test-all.ps1` in PowerShell |
| Run one scenario, isolated, on macOS or Linux | `scripts/test-all.sh target/one.log -- --locked -p facade-scenarios --test <file stem> <test name> -- --exact` |
| Check the protocol files and the API pages' examples | `scripts/test-all.sh target/protocol-check.log -- -p facade-base --test protocol_files --test guide_examples`; on Windows, `cargo test --locked -p facade-base --test protocol_files --test guide_examples`, as these two tests only compare files |
| Check that each commit builds, on macOS or Linux | `scripts/check-each-commit.sh "$(git merge-base origin/main HEAD)" HEAD` |
| Stress test | `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo run --release -p facade-scenarios --bin facade-stress` |

Reference: [Framework testing](docs/framework/quality/testing.md#commands). For manual checks, use a
[temporary Facade home](framework/README.md#try-it-in-a-temporary-facade-home).

An agent's terminal inherits the run's environment. `facade hook` uses `FACADE_AGENT` or `FACADE_RUN` to find the
run. MCP server entries can use `FACADE_RUN_TOKEN` to authenticate the relay.

In an agent's terminal, run `unset FACADE_AGENT FACADE_RUN FACADE_RUN_TOKEN` or, in PowerShell,
`Remove-Item Env:FACADE_AGENT, Env:FACADE_RUN, Env:FACADE_RUN_TOKEN -ErrorAction Ignore`. Then set `FACADE_HOME` to
the temporary home. Leave `FACADE_LAUNCH_ENV` set. The daemon uses it to undo the current run's changes to launch
settings before starting another agent.

### Facade Extension, in `extension/vscode/`

Use Node 24, as `../.nvmrc` says.

| Task | Command |
| --- | --- |
| Install the locked dependencies | `npm ci` |
| Compile the code and the tests | `npm run compile` |
| Run the unit tests, after compiling | `npm test`; one test alone with `npm test -- --grep "<words of the title>"` |
| Update and check the translations | `node scripts/l10n.mjs export` after changing a text, then `node scripts/l10n.mjs check` |
| Bundle | `npm run bundle` |
| Package, then check the packages | `npm run package`, then `npm run test:package` |
| Test the release tools, when they change | `node --test scripts/release.test.mjs` |
| Run the integration suite | `npm run test:integration`; on Linux, `xvfb-run -a npm run test:integration` |

`npm run package` takes Facade Framework's programs from the release that `facadeFrameworkVersion` in `package.json`
names; when a change touches `framework/`, set `FACADE_FRAMEWORK_PROGRAMS=source` to build them from it (DEV-10,
DEV-14). The integration suite runs the official VS Code that `VSCODE_EXECUTABLE` names, the standard installation on
macOS by default, with its own profile and fake CLIs only. Reference:
[Extension engineering](docs/extension/islands/engineering.md#commands) and
[Extension testing](docs/extension/quality/testing.md#commands).

### JetBrains plugin, in `extension/jetbrain/`

Use JDK 21 and Node 24, on macOS or Linux.

| Task | Command |
| --- | --- |
| Run the unit tests, then build the ZIP and inspect it | `./gradlew test checkPackage`; one test class alone with `./gradlew test --tests <class>` |
| Use that ZIP in a real IDE | `./gradlew ideTest`; one part alone with `FACADE_IT_ONLY=<part>` |
| Check it with JetBrains' Plugin Verifier, before a release | `./gradlew verifyPlugin` |

`FACADE_FRAMEWORK_PROGRAMS` works as for VS Code. `VERIFY_IDEA` names an installed IDE that the last two commands use as
well as IntelliJ IDEA 2025.2.4. The IDEs that `ideTest` starts have their own profile, project and Facade home and run a
fake CLI only. Reference: [Extension testing](docs/extension/quality/testing.md#jetbrains).

### Repository checks, from the root

Use Python 3.12. On Windows, run its `python` where a command says `python3`.

| Task | Command |
| --- | --- |
| Check the docs' links and rule IDs | `python3 -B ci/check_docs.py` |
| Compare `framework/islands.json` with the code and documentation | `python3 -B ci/check_islands.py`. Add `--write` to regenerate the island table and the lists of child islands before checking. |
| Run the CI policy tests on Linux as CI does, including the documentation and island checks | `python3 -B -m unittest discover -s ci` |
| Check the acceptance catalog | `python3 -B ci/acceptance.py catalog` |
| Show the acceptance table, which must equal `docs/process/ci-acceptance.md` | `python3 -B ci/acceptance.py table`; on Windows, `python -X utf8 -B ci/acceptance.py table`, as the table has non-ASCII characters |

## Checks a change needs

- **Docs only:** run `python3 -B ci/check_docs.py`. Skip the code suites (DEV-23). If you change `daemon-api.md`,
  `daemon-api-types.md` or `keeper-api.md` in `docs/framework/spec/interfaces/`, also run the protocol check above.
  If you change `docs/framework/glossary.md` or `docs/framework/islands/architecture.md`, also run the island check.
  Keep `docs/process/ci-acceptance.md` identical to the output of `python3 -B ci/acceptance.py table`.
  Follow each changed link and anchor, and check each stated command, interface or effect against its source (ENG-12).
- **`framework/`:** format, lint, the island check and `scripts/test-all.sh`. Run the per-commit check before
  delivering a branch (ENG-3). For wire or storage changes, also run the
  [compatibility checks](docs/framework/islands/engineering.md#compatibility-checks) (ENG-9).
- **`extension/`:** compile, unit tests, translations, the release tools' tests when they changed, the docs check,
  bundle, package, package checks and the integration suite; record the editor version and the results (DEV-21).
- **`extension/jetbrain/`:** the unit tests, the package check, `ideTest` and the docs check instead, and `verifyPlugin`
  before a release. A change to what both editors use, in `extension/l10n/`, `media/`, `scripts/` or `test/`, needs the
  checks of both.
- **`ci/`:** `python3 -B -m unittest discover -s ci`, on Linux.
- Run a failing test again alone before drawing a conclusion (ENG-22).

## Code style

- **Everywhere:** documents, comments and commit messages are in English.
- **Facade Framework:** rustfmt at 100 columns, and Clippy with warnings as errors; `clippy.toml` forbids
  `std::env::vars` and `std::env::args`, so use `vars_os` and `args_os`. The crates depend one way: base and screen,
  then kernel, then drivers, keeper and daemon, then facade; the kernel and the daemon use the drivers crate only in
  their tests, and the relay depends on no other Facade Framework crate.
  Keep the [rules between islands](docs/framework/islands/architecture.md#rules-between-islands) (ENG-5).
  CLI names stay in the drivers crate, except in tests and the texts a model reads. If only one or two CLIs need a
  behavior, keep it in their drivers even if the code names no CLI (ARCH-6). Platform code stays in base's platform
  and bootstrap modules, the keeper and the relay (ENG-6).
- **Facade Extension:** TypeScript in strict mode. Use only VS Code's public extension API, apart from the one internal
  DEV-2 names, and workbench commands a person can bind to a key, never an internal or underscore-prefixed command; use
  nothing newer than VS Code 1.105, the minimum both manifests declare (DEV-1 to DEV-3). Keep the island
  map and the layers that `npm test` checks (ISL-1 to ISL-11). Every text a person reads goes through `vscode.l10n.t`
  or a manifest `%key%` (DEV-18). Test code never ships (DEV-8). The JetBrains plugin is Kotlin. It uses only what the
  IntelliJ Platform offers to plugins, from build 252 on (JB-40), and keeps to its own island map (JB-21).

## Rule IDs

Facade Framework and Facade Extension specify their behavior as numbered rules, such as `NET-12` or `PICK-3`; each
product's documentation README lists its prefixes. A change to behavior cites the IDs of the rules it implements or
changes in code comments, test names and commit messages. A released ID is never reused.
`python3 -B ci/check_docs.py`, which `python3 -B -m unittest discover -s ci` also runs, checks that every ID cited in
`framework/`, `extension/vscode/src/`, `extension/vscode/scripts/`, `extension/vscode/media/`,
`extension/scripts/`, `extension/media/`, `extension/test/` and `ci/` is defined in its product's
documents, and that relative links in the documentation resolve.

To change behavior, amend the owning rule first, then the pages that cite it, then the code; the documents change in
the same change as the code (ENG-10). A new rule takes the next free number of its prefix. Each product's
documentation README says how its pages and rules are written: Writing these documents for the
[Framework](docs/framework/README.md#writing-these-documents) and the
[Extension](docs/extension/README.md#writing-these-documents).

## Branches, commits and pull requests

- Work on a `feature/<number>-<name>` branch. Take the next number that no local or remote branch uses; the branch
  sequence is independent of pull request numbering. Facade Framework branches start from the open release branch,
  `release/framework-<version>`, and all Framework work follows [releases](docs/framework/release/README.md): the
  scope, the roles, what the owner approves, and how a version reaches `main`. Facade Extension branches start from
  `main`.
- Stage, commit, push, open a pull request, merge or release only when asked. Merging into `main`, pushing, releasing
  and deleting a remote branch wait for the owner (ENG-30). `main` takes only `--no-ff` merges, after review; Facade
  Framework reaches `main` only through its release pull request.
- **Facade Framework:** a branch is its base and then its commits in a straight line, one to three per item, with no
  merge commits, no work in progress and no `fixup!` left (ENG-2). Every commit builds and leaves `Cargo.lock` as it
  is (ENG-3), and ends with a `Change: FW-<n>` trailer naming its record in the
  [change register](docs/framework/changes/README.md) (REL-13). Text a person sees lands only after its exact words are
  approved (REL-11).
- **Facade Extension:** a branch is `main` and then one commit per island, in a straight line, with no merge commits,
  no work in progress and no `fixup!` left.
- In both, fix a commit with `fixup! <its title>`, then squash with `git rebase --autosquash <base>`.
- **Commit messages** for Facade Framework and Facade Extension use the title format `<island>: <what it does>`.
  Examples include `daemon: …`, `panel: …`, `extension tests: …` and `docs/extension: …`. For Facade Framework, use
  the full name of the island with primary responsibility, as listed in `framework/islands.json`. A nested island's
  name includes its parent, as in `kernel/runtime`. Use the folder name if the change affects no island. In the
  body, cite the relevant rule IDs and explain what the affected part owns, how it is organized and what behavior
  changed. Commit messages, code and comments describe what the code does. Do not use process terms such as freeze,
  spec or step. Do not link to planning files (ENG-4).
- Working files, such as plans, freezes, reviews and progress notes, stay in `docs/plans/<feature>/` and are never
  committed (ENG-11). The [Framework](docs/framework/changes/README.md) and
  [Extension](docs/extension/changes/README.md) change registers are tracked in Git.
- By the paths a pull request changes, CI runs the workflows `Framework checks`, `Extension checks`,
  `JetBrains checks`, `Extension Remote SSH` and `CI acceptance shadow`.

## Working safely

- Follow current user instructions, and preserve unrelated tracked, untracked and ignored files.
- Never use the owner's live editor windows or agents as test subjects, and never touch the owner's `~/.facade`:
  tests and trials run in a temporary Facade home, named by `FACADE_HOME` (ENG-23).
- Every editor a test or trial starts gets its own temporary user-data and extensions folders. Facade Extension's test
  editors are the official VS Code, never Facade IDE, with their own shared-data folder too (DEV-24, DEV-25). Never
  run an installed editor against the owner's profile, not even for its version (DEV-28).
- Real CLIs start only after the owner approves. In Facade Framework release work, ask through the TPM. Elsewhere,
  ask the owner. Run them only in isolated state (ENG-24, DEV-31). Automated tests use fake CLIs, and a test
  `facade.json` turns off every built-in CLI it does not point at a fake (DEV-30).
- End only the processes your run started; never kill processes by name (ENG-25, DEV-27). Guard every `rm -rf`, as in
  `rm -rf "${W:?}/${S:?}"` (ENG-26).
- Do not use `git stash`: all worktrees share one stack (ENG-27). Never delete the worktree you run in (ENG-28).
- Pass a credential that a real-CLI run needs only as `${env:NAME}`, never written to a file (DEV-31).
- Validate the affected paths, build tools and behavior. Report the checks actually run, their results and any
  remaining limitations.

## README approval

Obtain the repository owner's explicit prior approval before making any change to the repository-root
`README.md`, including link-only, formatting and automated edits. This approval rule applies only to that file.
