# Facade Code

This repository holds Facade Code's three products: Facade Framework, Facade Extension and Facade IDE. Each keeps its
own code, package manifest and build; GitHub workflows and repository-wide files stay at the root. Documentation lives
under `docs/`.

This file gives coding agents the rules for the whole repository. [extension/AGENTS.md](extension/AGENTS.md) and
[ide/AGENTS.md](ide/AGENTS.md) add the rules for their folders; where two of these files differ, the one closest to
the file being changed wins. The user's current instructions come before all of them. People start with
[CONTRIBUTING.md](CONTRIBUTING.md).

## Where things are

| Product | Code | Built with | Read before changing it |
| --- | --- | --- | --- |
| Facade Framework | `framework/` | Rust | [framework/README.md](framework/README.md), [docs/framework/README.md](docs/framework/README.md), [Framework engineering](docs/framework/islands/engineering.md) |
| Facade Extension | `extension/` | TypeScript, Node 24 | [extension/AGENTS.md](extension/AGENTS.md), [docs/extension/README.md](docs/extension/README.md), [Extension engineering](docs/extension/islands/engineering.md) |
| Facade IDE | `ide/` | TypeScript, Node 24; a fork of VS Code | [ide/AGENTS.md](ide/AGENTS.md), [docs/ide/engineering.md](docs/ide/engineering.md) |

- Run Facade IDE's development commands from `ide/`, and open that folder to use its editor settings and tools. Do
  not integrate or replace the IDE's former built-in agent extension unless asked.
- For Facade Framework, the [island index](docs/framework/islands/architecture.md#islands) names each island's owner,
  interfaces and checks. Use the [Shell interface](docs/framework/spec/interfaces/shell.md) for Shell commands,
  [Framework engineering](docs/framework/islands/engineering.md#tests) for test isolation and cleanup, and the
  [compatibility review](docs/framework/islands/engineering.md#compatibility-contracts) for changes to published APIs
  or stored data. Changes to YOLO, reach, run tokens or SSH keys follow the security page's
  [change guide](docs/framework/spec/security.md#change-guide).
- CI is described in [docs/process/ci.md](docs/process/ci.md), release notes and changelogs in
  [docs/process/release.md](docs/process/release.md).
- Translated repository documents are in `docs/locales/`; the IDE's runtime translations stay in `ide/locales/`.

## Commands

Run each product's commands from its folder, and the repository checks from the root. Each table summarizes the page
linked under it, and the page wins where they differ.

### Facade Framework, in `framework/`

`rust-toolchain.toml` pins the Rust toolchain, and `rustup toolchain install` installs it. Windows builds use MSVC.

| Task | Command |
| --- | --- |
| Build | `cargo build` |
| Format | `cargo fmt --check` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| Run every test, isolated | `scripts/test-all.sh`; on Windows, `scripts\test-all.ps1` in PowerShell |
| Run one scenario, isolated, on macOS or Linux | `scripts/test-all.sh target/one.log -- --locked -p facade-scenarios --test <file stem> <test name> -- --exact` |
| Check the protocol files and the API pages' examples | `scripts/test-all.sh target/protocol-check.log -- -p facade-base --test protocol_files --test guide_examples`; on Windows, `cargo test --locked -p facade-base --test protocol_files --test guide_examples`, as these two tests only compare files |
| Check that each commit builds, on macOS or Linux | `scripts/check-each-commit.sh "$(git merge-base origin/main HEAD)" HEAD` |
| Stress test | `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo run --release -p facade-scenarios --bin facade-stress` |

Reference: [Framework testing](docs/framework/quality/testing.md#commands). To try the programs by hand, use a
temporary Facade home as [framework/README.md](framework/README.md#try-it-in-a-temporary-facade-home) shows. In an
agent's terminal, first run `unset FACADE_AGENT`, or `Remove-Item Env:FACADE_AGENT` in PowerShell; otherwise `facade`
acts for that agent.

### Facade Extension, in `extension/`

Use Node 24, as `.nvmrc` says.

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

### Facade IDE, in `ide/`

Use Node 24, as `.nvmrc` says; the install refuses other major versions.

| Task | Command |
| --- | --- |
| Install | `npm install` |
| Finish a fresh install, once | `cp node_modules/@vscode/codicons/dist/codicon.ttf src/vs/base/browser/ui/codicons/codicon/`, then `npm run gulp compile-extensions` |
| Build while iterating | `npm run transpile-client` |
| Run | `./scripts/code.sh --user-data-dir=<dir> --extensions-dir=<dir>`; on Windows, `scripts\code.bat` with the same flags |
| Check | `npm run valid-layers-check`, `npm run stylelint` and `npm run gulp -- hygiene` |
| Run unit tests | `./scripts/test.sh --grep <pattern>`; on Windows, `scripts\test.bat` |
| Check the translations | `node build/lib/facade/checkTranslations.ts` |
| Build a release | `npm run release-mac` or `npm run release-win`, set up as [IDE release](docs/ide/release.md) says |

Without the two steps that finish a fresh install, every icon is an empty box and the built-in extensions fail to
activate. Reference: [IDE engineering](docs/ide/engineering.md#working-on-it).

### Repository checks, from the root

Use Python 3.12. On Windows, run its `python` where a command says `python3`.

| Task | Command |
| --- | --- |
| Check the docs' links and rule IDs | `python3 -B ci/check_docs.py` |
| Run the CI policy tests, the docs check among them, on Linux as CI does | `python3 -B -m unittest discover -s ci` |
| Check the acceptance catalog | `python3 -B ci/acceptance.py catalog` |
| Show the acceptance table, which must equal `docs/process/ci-acceptance.md` | `python3 -B ci/acceptance.py table`; on Windows, `python -X utf8 -B ci/acceptance.py table`, as the table has non-ASCII characters |

## Checks a change needs

- **Docs only:** `python3 -B ci/check_docs.py`, not the code suites (DEV-23). Code reads two kinds of page, though:
  after changing `daemon-api.md`, `daemon-api-types.md` or `keeper-api.md` in `docs/framework/spec/interfaces/`, run
  the protocol check above; and keep `docs/process/ci-acceptance.md` equal to `python3 -B ci/acceptance.py table`.
  Follow each changed link and anchor, and check each stated command, interface or effect against its source (ENG-12).
- **`framework/`:** format, lint and `scripts/test-all.sh`; before delivering a branch, the per-commit check (ENG-3).
  A wire or storage change also runs the
  [compatibility checks](docs/framework/islands/engineering.md#compatibility-checks) (ENG-9).
- **`extension/`:** compile, unit tests, translations, the release tools' tests when they changed, the docs check,
  bundle, package, package checks and the integration suite; record the editor version and the results (DEV-21).
- **`ide/`:** the Check row and the tests that cover the change. Run `npm run stylelint` even when only CSS changed,
  and the translations check when Facade's texts changed.
- **`ci/`:** `python3 -B -m unittest discover -s ci`, on Linux.
- Run a failing test again alone before drawing a conclusion (ENG-22).

## Code style

- **Everywhere:** documents, comments and commit messages are in English.
- **Facade Framework:** rustfmt at 100 columns, and Clippy with warnings as errors; `clippy.toml` forbids
  `std::env::vars` and `std::env::args`, so use `vars_os` and `args_os`. The crates depend one way: base and screen,
  then rules, then keeper and daemon, then facade; the relay depends on no other Facade Framework crate. Keep the
  [rules between islands](docs/framework/islands/architecture.md#rules-between-islands) (ENG-5): CLI names stay in
  the rules crate, apart from tests and the texts a model reads, and platform code stays in base's platform, the
  keeper and the relay (ENG-6).
- **Facade Extension:** TypeScript in strict mode. Use only VS Code's public extension API, apart from the one internal
  DEV-2 names, and workbench commands a person can bind to a key, never an internal or underscore-prefixed command; use
  nothing newer than VS Code 1.105, the minimum both manifests declare (DEV-1 to DEV-3). Keep the island
  map and the layers that `npm test` checks (ISL-1 to ISL-11). Every text a person reads goes through `vscode.l10n.t`
  or a manifest `%key%` (DEV-18). Test code never ships (DEV-8).
- **Facade IDE:** follow VS Code's [coding guidelines](ide/.github/copilot-instructions.md#coding-guidelines). Keep
  Facade's files together; in VS Code's files, add optional hooks rather than rewrite their logic; every feature has a
  switch, and off means stock VS Code, except the workspace, which is the product. Build a Git command with
  `execFile` and an argument array, never as a shell string, and add no call site for rebase, `reset --hard` or
  `push --force`.

## Rule IDs

Facade Framework and Facade Extension specify their behavior as numbered rules, such as `NET-12` or `PICK-3`; each
product's documentation README lists its prefixes. A change to behavior cites the IDs of the rules it implements or
changes in code comments, test names and commit messages. A released ID is never reused.
`python3 -B ci/check_docs.py`, which `python3 -B -m unittest discover -s ci` also runs, checks that every ID cited in
`framework/`, `extension/src/`, `extension/scripts/`, `extension/media/` and `ci/` is defined in its product's
documents, and that relative links in the documentation resolve.

To change behavior, amend the owning rule first, then the pages that cite it, then the code; the documents change in
the same change as the code (ENG-10). A new rule takes the next free number of its prefix. Each product's
documentation README says how its pages and rules are written: Writing these documents for the
[Framework](docs/framework/README.md#writing-these-documents) and the
[Extension](docs/extension/README.md#writing-these-documents).

## Branches, commits and pull requests

- Work on a `feature/<number>-<name>` branch from `main`. Take the next number that no local or remote branch uses;
  it is not the pull request's number ([branch discipline](docs/ide/engineering.md#branch-discipline)).
- Stage, commit, push, open a pull request, merge or release only when asked. Merging into `main`, pushing, releasing
  and deleting a remote branch wait for the owner (ENG-30). `main` takes only `--no-ff` merges, after review.
- **Facade Framework and Facade Extension:** a branch is `main` and then one commit per island, in a straight line,
  with no merge commits, no work in progress and no `fixup!` left (ENG-2). In `framework/`, every commit builds and
  leaves `Cargo.lock` as it is (ENG-3). Fix a commit with `fixup! <its title>`, then squash with
  `git rebase --autosquash <base>`.
- **Facade IDE:** merge, never rebase.
- A branch must not change `ide/` together with `framework/` or `extension/`. Split such a change into a branch for
  `ide/` and a branch for the rest.
- **Commit messages** for Facade Framework and Facade Extension: the title is `<crate or module>: <what it does>`,
  such as `daemon: …`, `panel: …`, `extension tests: …` or `docs/extension: …`. The body says what the changed part
  owns, how it is split and what behavior changed, citing the rule IDs. Like code and comments, it says what the code
  does, with no process words such as island, freeze, spec or step, and no links to planning files (ENG-4).
- Working files, such as plans, freezes, reviews and progress notes, stay in `docs/plans/<feature>/` and are never
  committed (ENG-11).
- By the paths a pull request changes, CI runs the workflows `Framework checks`, `Extension checks`,
  `Extension Remote SSH` and `CI acceptance shadow`. Facade IDE has no pull-request workflow: run its checks locally.

## Working safely

- Follow current user instructions, and preserve unrelated tracked, untracked and ignored files.
- Never use the owner's live editor windows or agents as test subjects, and never touch the owner's `~/.facade`:
  tests and trials run in a temporary Facade home, named by `FACADE_HOME` (ENG-23).
- Every editor a test or trial starts gets its own temporary user-data and extensions folders. Facade Extension's test
  editors are the official VS Code, never Facade IDE, with their own shared-data folder too (DEV-24, DEV-25). Never
  run an installed editor against the owner's profile, not even for its version (DEV-28).
- Run a real CLI only when asked, and only in isolated state; never run a real Qwen probe (ENG-24, DEV-31). Automated
  tests use fake CLIs, and a test `facade.json` turns off every built-in CLI it does not point at a fake (DEV-30).
- End only the processes your run started; never kill processes by name (ENG-25, DEV-27). Guard every `rm -rf`, as in
  `rm -rf "${W:?}/${S:?}"` (ENG-26).
- Do not use `git stash`: all worktrees share one stack (ENG-27). Never delete the worktree you run in (ENG-28).
- Pass a credential that a real-CLI run needs only as `${env:NAME}`, never written to a file (DEV-31).
- Validate the affected paths, build tools and behavior. Report the checks actually run, their results and any
  remaining limitations.

## README approval

Every `README.md` in this repository is protected, including the root file, nested files and translations.
Obtain the repository owner's explicit prior approval before creating, editing, deleting, translating, renaming
or moving any of them. This covers link-only, formatting and automated edits.
