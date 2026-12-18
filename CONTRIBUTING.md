# Contributing to Facade Code

Facade Code runs agent CLIs such as Claude Code and Codex alongside your code and lets them work together across
windows and machines. We develop two products in the open at
[github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

| Product | What it is | Code |
| --- | --- | --- |
| Facade Framework | Runs the agent CLIs across your machines, with `facade` for people and scripts and `facade-mcp` for agents and apps | `framework/`, in Rust |
| Facade Extension | Brings those agents into VS Code: a panel of agents and their terminals | `extension/vscode/`, in TypeScript |

This guide explains how to report bugs, suggest improvements, build and test each product, and submit changes to
`main`. Follow [the security policy](SECURITY.md) to report vulnerabilities privately. Coding agents also follow
[AGENTS.md](AGENTS.md).

## Bugs and ideas

Issues are for bugs and ideas. To learn how Facade Code works, read the [README](README.md) and the
[documentation](docs/README.md); a mistake in them is a bug like any other.

Search the [existing issues](https://github.com/y5ez3g/facadecode/issues) first, then open one with the Bug report or
Feature request template.

For a bug, say:

- what you did, what you expected, and what happened instead;
- which product and version, as the table below shows, and your operating system;
- for an agent problem, which agent CLI and which version;
- any log lines that show the problem, with tokens, keys and other private details removed. Facade Framework keeps its
  logs in `framework/logs/` inside your Facade home, which is `~/.facade` unless `FACADE_HOME` names another folder.

| Product | Where to find its version |
| --- | --- |
| Facade Framework | `facade --version`, which prints `facade <build>`. |
| Facade Extension | The version of Facade Code in VS Code's Extensions view |

For an idea, say what you want to get done, not only the change you have in mind.

A problem in an agent CLI itself, such as Claude Code or Codex, belongs to that CLI's vendor. Report it here when
Facade Code starts, reads or types into a CLI wrongly.

## Build and test

Each product builds on its own, from its folder. Facade Framework's and Facade Extension's tests are isolated: they use
temporary Facade homes and editor profiles, with fake agent CLIs, so they never touch your own agents, editor or CLI
accounts. Do the same when you try a build by hand: use a temporary Facade home, as
[framework/README.md](framework/README.md#try-it-in-a-temporary-facade-home) shows, and new editor folders.

### Facade Framework

Install Rust with [rustup](https://rustup.rs). In `framework/`, `rustup toolchain install` installs the version that
`rust-toolchain.toml` pins. On Windows, Rust builds with the MSVC toolchain.

```sh
cd framework
cargo build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # on Windows, in PowerShell: scripts\test-all.ps1
```

`scripts/test-all.sh` runs the test suite in an isolated temporary directory. It fails if a test fails, if anything
writes to the isolated home directory, or if the run leaves a process behind. See
[Framework testing](docs/framework/quality/testing.md#commands) for other checks, including the per-commit build check
and the stress test.

#### Adding a dialog

1. Add a JSON recording to [tests/dialogs](framework/crates/rules/tests/dialogs/). Copy the fields from
   [an example](framework/crates/rules/tests/dialogs/claude-2.1.348-chrome-120x30.json).
   Keep the terminal size and encode the CLI's UTF-8 output from startup through the last complete draw
   as the JSON string `output`. Remove private data without moving columns. Set `hold` to `true` for a
   dialog and `false` for an ordinary screen. The test replays the output in a fresh terminal.
2. Add a case-insensitive Rust regular expression to `dialogs` in `framework/rules/<cli>.json`.
   Match a whole row. Use `controls` for key hints, including one instruction wrapped over two
   adjacent rows, and `search_or_sign_in` for search and sign-in notices. Both count in the last six
   nonblank rows.
   Use `list_controls` only for a complete row of keyboard instructions in a searchable list or a line that
   shows a shell command is running. The reader checks every row for these patterns (MSG-59).
   Replay checks the rule's patterns on their own, then the complete wait check.
   A match can hold delivery, change its
   failure reason, show Waiting for you and pause startup (MSG-30, MSG-48, MSG-59, START-45).
   Include an ordinary screen to guard against false matches.
3. From `framework/` run `scripts/test-all.sh target/dialogs.log -- --locked -p facade-rules --test dialogs`,
   then the [rules tests](docs/framework/quality/testing.md#commands). Failures appear in `target/dialogs.log.full` and
   `target/dialogs.log.stderr`.

### Facade Extension

Install Node 24, the version `extension/.nvmrc` names.

```sh
cd extension/vscode
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # on Linux: xvfb-run -a npm run test:integration
```

`npm run package` takes Facade Framework's programs from the release that `facadeFrameworkVersion` in
`extension/vscode/package.json` names; when your change touches `framework/`, set `FACADE_FRAMEWORK_PROGRAMS=source` to build
them from it. The integration suite runs the official VS Code that `VSCODE_EXECUTABLE` names, with its own profile and
fake CLIs. Set that variable on Linux and Windows; on macOS, the standard installation is the default.
[Extension testing](docs/extension/quality/testing.md#commands) has the details.

### Documentation

From the repository's root, with Python 3.12, `python3 -B ci/check_docs.py` checks that every relative link in the
documentation leads to a file and that every rule ID the code cites is defined. A change to documentation alone runs
this check, not the code suites, unless it changes a page that code reads: the daemon and keeper API pages in
`docs/framework/spec/interfaces/`, which Facade Framework's protocol tests check, or `docs/process/ci-acceptance.md`,
which must equal what `python3 -B ci/acceptance.py table` prints. On Windows, run Python 3.12's `python` in place of
`python3`, and run the table as `python -X utf8 -B ci/acceptance.py table`.

## Make a change

### Before you start

- **Behavior starts from its specification.** Open an issue to discuss a change to behavior first, or point to the
  rule it implements. Facade Framework and Facade Extension specify their behavior as numbered rules, such as `NET-12`
  or `PICK-3`, in [docs/framework/](docs/framework/README.md) and [docs/extension/](docs/extension/README.md).
- **Published interfaces and stored data need the repository owner's approval first.** That covers the daemon and
  keeper protocols, the database, IDs, and the files the products save, as the
  [compatibility review](docs/framework/islands/engineering.md#compatibility-contracts) says (ENG-8).
- **README files need the owner's approval first**, before you create, edit, delete, translate, rename or move one, as
  the [README approval](AGENTS.md#readme-approval) rule says.
- **The owner starts dependency upgrades.** A change that needs a new or different dependency says why, and brings its
  lockfile change in the same commit (DEV-6).
- **Keep it simple.** Reviews apply the owner's
  [product principles](docs/framework/islands/engineering.md#product-principles): make the normal path excellent first;
  add complexity only for a security hole or data lost on the normal path; build the simplest version and optimize only
  after a stress test fails; write no code and no test for a problem nobody has seen.

### Specification, code and tests together

- Change the rule that owns the behavior first, then the pages that cite it, then the code. The documents change in
  the same change as the code (ENG-10).
- Cite the IDs of the rules a change implements or changes in code comments, test names and commit messages. A
  released ID is never reused.
- Unit tests change with the code they cover, and the fix of a bug that showed up comes with a test that fails without
  it (ENG-17, DEV-21). Run a failing test again alone before you draw a conclusion (ENG-22).
- Facade Extension translates every text a person reads in the same change. See [Localization](#localization).

### Branches and history

Branch from `main` as `feature/<number>-<name>`, with the next number that no local or remote branch uses. `main` takes
only `--no-ff` merges after review, so every pull request lands as a merge commit. A Facade Framework version is
assembled on its release branch first: the release manager brings a Framework pull request's commits onto the open
release branch, keeping their authors, and closes the pull request with a note of the commit and version
([releases](docs/framework/release/README.md)).

In Facade Framework and Facade Extension, a branch is a straight line
([history](docs/framework/islands/engineering.md#history)):

- The branch is its base and then small commits, each holding one logical change, within one island where it can:
  no merge commits, no work-in-progress commits, and no `fixup!` left when it merges (ENG-2). An island is a part of
  the code with its own interface, listed in each product's architecture
  ([Framework](docs/framework/islands/architecture.md#islands),
  [Extension](docs/extension/islands/architecture.md#islands)).
- In `framework/`, every commit builds, and Cargo leaves `Cargo.lock` as it is (ENG-3). CI builds each commit of a pull
  request that changes `framework/`.
- To answer a review, add a `fixup! <title of the commit it fixes>` commit, and squash the fixups with
  `git rebase --autosquash <base>` before the merge.

### Commit messages

Commit messages are in English. For Facade Framework and Facade Extension, the title is
`<crate or module>: <what it does>`, such as `daemon: …`, `panel: …`, `extension tests: …` or `docs/extension: …`.
The body says what the changed part owns, how it is split and what behavior changed, and cites the rule IDs. Like the
code and its comments, a message says what the code does: no process words, such as island, freeze, spec or step, and
no links to planning files (ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

This example shows the form only; it is not a real change.

## Pull requests

- Open the pull request against `main`, and say:
  - what changes and why, and the IDs of the rules it implements or changes;
  - which checks you ran, with their results, and which you could not run, such as the integration suite on an
    operating system you don't have.
- CI runs by the paths a pull request changes: `Framework checks` for `framework/`; `Extension checks` for
  `extension/`, `framework/` and `docs/extension/`; `Extension Remote SSH` for Facade Extension's and Facade
  Framework's code; and `CI acceptance shadow` for both products, their docs and `ci/`. Fix what fails.
- Nothing reaches `main` without review. The owner merges every pull request and makes every release.

## Localization

- **Facade Extension** ships every text a person reads in English and eleven languages, `zh-cn`, `zh-tw`, `pt-br`,
  `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr` and `pl`, in the same change as the code that says it (DEV-18). Say a text
  through `vscode.l10n.t` or a manifest `%key%`, run `node scripts/l10n.mjs export`, translate the new texts in
  `extension/l10n/`, and run `node scripts/l10n.mjs check` (DEV-19). Facade Framework, Facade Extension, CLI, YOLO and
  the CLIs' names stay untranslated (DEV-20).
- **Repository documents:** [docs/locales/](docs/locales/README.md) holds translations of the README, this guide and
  the security policy. They follow the English files, which win where the two differ.

## License

By contributing, you agree that your contributions are licensed under the project's [MIT license](LICENSE.txt).
There is no contributor license agreement to sign and no sign-off to add.
