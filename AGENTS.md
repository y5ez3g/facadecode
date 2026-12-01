# Facade Code

This repository contains Facade Extension, Facade Framework and the IDE source. Documentation lives under
`docs/`.

## Routing

- IDE source, dependencies, build scripts and tests: `ide/`. Read [ide/AGENTS.md](ide/AGENTS.md) and
  [docs/ide/engineering.md](docs/ide/engineering.md) before changing it.
- Standalone extension: `extension/`. Read [extension/AGENTS.md](extension/AGENTS.md) before changing it.
- IDE specifications: `docs/ide/`. The former `facade-code-spec/` directory has moved here.
- Translated repository documentation: `docs/locales/`. Runtime translations remain in `ide/locales/`.
- Extension specification: `docs/extension/`.
- Facade Framework lives in `framework/`. Read [framework/README.md](framework/README.md) and
  [Framework engineering](docs/framework/islands/engineering.md) before changing it. The
  [island index](docs/framework/islands/architecture.md#islands) identifies owners, interfaces and checks.
  Use the [Shell interface](docs/framework/spec/interfaces/shell.md) for Shell commands
  and [Framework engineering](docs/framework/islands/engineering.md#tests) for test isolation and cleanup.
  For published API and stored data changes, follow the
  [compatibility review](docs/framework/islands/engineering.md#compatibility-contracts).

Run IDE development commands from `ide/`; open that folder to use its existing editor settings and development tools.
Keep GitHub workflows and repository-wide metadata at the repository root. Each product keeps its own package manifest
and build process. Moving the repository does not authorize integrating or replacing the old built-in agent extension.

## Framework rules

Read [docs/framework/README.md](docs/framework/README.md) first: it lists the Framework specification, the reading
order and the rule ID prefixes. A change to behavior cites the IDs of the rules it implements or changes, for example
`NET-12`, in code comments, tests and commit messages. A released ID is never reused.
`python3 -B -m unittest discover -s ci` checks that every ID cited in `framework/`, `extension/src/` and `ci/` is
defined under `docs/framework/`, and that relative links in the documentation resolve.

## Working safely

Follow current user instructions and preserve unrelated tracked, untracked and ignored files. Work on a numbered
`feature/<number>-<name>` branch as specified in `docs/ide/engineering.md`; do not stage, commit, merge, push or release
unless requested. Never use the owner's live editor windows or agents as
test subjects. Editor tests use separate temporary user-data and extensions directories. Test real CLIs only in isolated
state; do not run real Qwen probes.

Validate the affected paths, build tools and behavior. Report checks actually run and any remaining limitations.

## README approval

Every `README.md` in this repository is protected, including the root file, nested files and translations.
Obtain the repository owner's explicit prior approval before creating, editing, deleting, translating, renaming
or moving any of them. This covers link-only, formatting and automated edits.
