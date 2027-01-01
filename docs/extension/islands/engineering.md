# Engineering

## Guide

How Facade Extension is worked on: the editor APIs it may use, where its files are and how it is built, how it is
packaged and released, how its words reach every language, the checks a change passes, and how tests keep the person's
editor and CLIs out of reach. The team, the way from a spec to `main` and most working rules are Facade Framework's
[engineering](../../framework/islands/engineering.md), and they hold for the extension as the table below says; this page
keeps what is the extension's own. Its code's design is in [architecture](architecture.md), its tests in
[testing](../quality/testing.md), and how a candidate is accepted in [acceptance](../quality/acceptance.md).

### JetBrains client

The editor API, Window Component, VSIX and publishing rules below refer to VS Code.
For the Kotlin plugin use the [project and UI rules](../spec/jetbrains.md), the
[island page](jetbrains.md) and the [Gradle checks](../quality/testing.md#jetbrains). A tag `jetbrains/<version>`
releases a trial version ([JB-44](../spec/jetbrains.md)).
Both clients use isolated homes, fake CLIs and dedicated test editor profiles. Each loads the same
Framework release using the staging tools in `extension/scripts/`. Run builds that stage programs into
one checkout's `extension/bin/` sequentially.

### Rules

#### Facade Framework's rules that hold here

| Topic | Rule | For the extension |
| --- | --- | --- |
| Product principles | [ENG-1](../../framework/islands/engineering.md) | The owner's principles decide every trade-off: the normal path first, no complexity for a problem nobody has seen |
| History | [ENG-2](../../framework/islands/engineering.md), [ENG-4](../../framework/islands/engineering.md), [ENG-27](../../framework/islands/engineering.md) | One commit per island in a straight line; a title such as `panel: …`, `extension tests: …` or `docs/extension: …`; no `git stash`. A change to behavior cites the IDs of the rules it implements or changes |
| Islands | [ENG-5](../../framework/islands/engineering.md) | The bar raiser checks a freeze and a delivery against [ISL-1](architecture.md) to [ISL-11](architecture.md), which `npm test` also runs |
| Compatibility | [ENG-8](../../framework/islands/engineering.md), [ENG-9](../../framework/islands/engineering.md) | The extension's contracts are its use of the Daemon API ([CALL-1](../spec/interfaces/framework.md) to [CALL-14](../spec/interfaces/framework.md)), the files of its extension folder ([DATA-1](../spec/interfaces/storage.md) to [DATA-12](../spec/interfaces/storage.md)) and the upgrade from 0.1.5 ([WIN-22](../spec/window.md)); [acceptance](../quality/acceptance.md) has their previous-build journeys |
| Docs and working files | [ENG-10](../../framework/islands/engineering.md) to [ENG-12](../../framework/islands/engineering.md) | A change to behavior changes its rule in `docs/extension/` in the same change; working files stay in `docs/plans/<feature>/` |
| Release | [ENG-13](../../framework/islands/engineering.md), [ENG-30](../../framework/islands/engineering.md) | The release workflow of DEV-15, DEV-16 and DEV-33, for both products; only the owner approves publishing |
| Tests | [ENG-16](../../framework/islands/engineering.md) to [ENG-18](../../framework/islands/engineering.md), [ENG-21](../../framework/islands/engineering.md), [ENG-22](../../framework/islands/engineering.md) | No new tests while code is written; unit tests change with the code; boundary cases move with their interface; temporary homes; a failing test run again alone |
| Safety | [ENG-23](../../framework/islands/engineering.md) to [ENG-25](../../framework/islands/engineering.md) | Nobody touches the owner's `~/.facade`, editor windows or agents; real CLIs only in isolated state; end only the processes a run started |

#### Editor APIs

1. **DEV-1** Facade Extension uses VS Code's public extension API alone: no proposed API, no internal or
   underscore-prefixed command, no guessed command context, no change to the editor's own files. Where the API has
   nothing for a task, it runs a workbench command a person can bind to a key: `workbench.action.pinEditor` and
   `unpinEditor` for a tab's pin mark; `focusFirstEditorGroup` to `focusEighthEditorGroup`, `focusNextGroup`,
   `focusPreviousGroup`, `openEditorAtIndex1` to `openEditorAtIndex9` and `lastEditorInGroup` to bring a tab to the front
   of its group; `openSettings2` and `openRemoteSettings` for Open Settings; `reloadWindow`.
2. **DEV-2** The one exception is the Quick Pick's own `update`, which the extension host passes to the workbench as it
   is: Filter Agents and New Agent's Location step send it `hideCheckAll` and mark their row buttons `alwaysVisible`
   ([PICK-8](../spec/pickers.md)). The extension looks for `update` first and works on without it, the pickers then looking as VS Code draws
   them. No other internal is used.
3. **DEV-3** The oldest editor Facade Extension supports is VS Code 1.105. Both manifests declare `engines.vscode`
   `^1.105.0`, and the code compiles against `@types/vscode` 1.105.0, so an API newer than that does not compile until the
   minimum is raised.
4. **DEV-4** The icon fonts are maintained assets: `scripts/robot-icons.py` draws the 16 robots into `media/robots.woff`
   and their images under `../media/agents/`, and `scripts/agent-icons.py` the built-in CLIs' logos into
   `media/agent-icons.woff`, with fontTools 4.60.1 (and Pillow 11.3.0 for the logos) in a temporary virtual
   environment. `scripts/codicons.py` keeps the codicons Facade Extension draws from its own font, `new-session`,
   `folder`, `repo`, `worktree` and `ellipsis`, in `media/codicons.woff`, from VS Code 1.149.0's `codicon.ttf`, and
   `scripts/logo-icon.py` draws `../media/facade.svg` into `media/facade-logo.woff` with skia-pathops 0.9.2. Packaging
   and running need no Python.

#### Layout and build

5. **DEV-5** Run VS Code commands in `extension/vscode/`. Paths below are relative to that directory.
   Git ignores the client build in `build/`, staged programs in `../bin/` and downloads in
   `../.framework-release/`. The build leaves source folders untouched.

   | Path | Holds |
   | --- | --- |
   | `package.json`, `package-lock.json`, `tsconfig.json`, `tsconfig.fixture.json`, `../.nvmrc` | The workspace extension's manifest, its locked dependencies, the TypeScript projects, the Node version |
   | `README.md`, `CHANGELOG.md`, `GUIDE.md`, `../AGENTS.md`, `../LICENSE.txt`, `../ThirdPartyNotices.txt` | The store page, the release notes, the person's guide, the agents' guide, the license and notices |
   | `src/` | The code by layer ([ISL-7](architecture.md)), its unit tests in `src/test/`, the integration suite in `src/test/integration/` |
   | `../l10n/` | Every translation (DEV-18) |
   | `media/` | VS Code fonts, panel styles, icons and settings schema |
   | `../media/` | Shared brand and CLI images, merged into the same packaged media directory |
   | `../scripts/` | Framework staging and native package checks |
   | `../test/` | Simulated CLI shared by editor integration suites |
   | `scripts/` | Build, package, release and translation tools, and their tests; the panel's measurement |
   | `window/` | The Window Component's manifest and README |
   | `archive/` | The catalog of the versions first published to the stores (DEV-17) |
   | `build/` | `out/` (compiled code and tests), `extension/` and `window/` (the shipped stages), `extension-it/` (the integration suite's), `vsix/`, `framework/` (standalone archives) |

6. **DEV-6** The extension builds with Node 24, as `../.nvmrc` says. A clean checkout and CI install with `npm ci` from the
   committed lockfile; `npm install` is for a deliberate change of dependencies, reviewed with its lockfile. Either way
   `scripts/postinstall.mjs` makes node-pty's `spawn-helper` executable for the unit tests.
7. **DEV-7** Every build assembles the shipped stage, `build/extension/`, anew: the manifest without its scripts and
   dependencies, its translations beside it, the merged contents of `media/` and `../media/`, the license and the third-party notices, the changelog, and the
   README without its repository block, the text between `<!-- repository-only:start -->` and
   `<!-- repository-only:end -->`. A README without markers is copied whole; markers that are not one such pair fail the
   build; the source README is never rewritten.
8. **DEV-8** Test code never ships. The shipped build defines `FACADE_TEST_MODE` as false, so the test commands ([CMD-16](../spec/interfaces/commands.md))
   and the page's test probe are compiled out. `scripts/build-it.mjs` builds the integration suite's own extension, with
   them, into `build/extension-it/`, which no package takes.

#### Packaging and release

The Product release workflow, `.github/workflows/extension-release.yml`, releases both products, each from its own
tag, as Facade Framework's [ENG-13](../../framework/islands/engineering.md) asks. A Facade Extension release is seven
VSIXs: the workspace extension for each of six targets, each carrying Facade Framework's programs for that target, and
the Window Component, one file for every target. A Facade Framework release is a standalone archive for each target
and the installers ([Release files](#release-files)).

```mermaid
flowchart LR
    S["source tree"] --> B["npm run package<br/>on each native runner"]
    F["Facade Framework programs<br/>FACADE_FRAMEWORK_PROGRAMS"] --> B
    B --> V["7 VSIXs, checked by npm run test:package"]
    V --> P["prepare: GitHub Pre-release<br/>signed, verified, no notes"]
    A["a Framework tag:<br/>6 archives and the installers"] --> P
    P --> M["mirror: facadecode.com/releases/"]
    M --> U["publish, after the owner's notes"]
    U --> X["Extension: Marketplace and Open VSX,<br/>then a stable Release, never Latest"]
    U --> L["Framework: the website's marker,<br/>then GitHub's Latest"]
```

9. **DEV-9** The workspace extension and the Window Component share one release version. The `facadeFrameworkVersion`
   field in `extension/vscode/package.json` declares the bundled Framework release. It must match the workspace version in
   `framework/Cargo.toml`. Packaging checks both version matches and the bundled programs' version. It also checks that
   `src/base/frameworkProtocol.ts` matches `framework/protocol/protocol.ts`.
   `node scripts/release.mjs version <product>/<version>` changes one product's manifests and lockfile.
10. **DEV-10** Facade Framework's programs come from where `FACADE_FRAMEWORK_PROGRAMS` says:

    | Value | Programs |
    | --- | --- |
    | unset or `release` | The signed programs of the GitHub release `framework/<facadeFrameworkVersion>`, downloaded over HTTPS without credentials, refused where the archive differs from the release's `SHA256SUMS` or, where the host checks signatures (Windows and macOS), a program's signature is not valid |
    | `source` | Built from `framework/` in release mode; on Linux a static musl build that runs on every Linux |
    | a folder | That folder's programs as they are, such as an installed Facade Framework's build folder, which packaging only reads |

    Packaging records the build the programs report and refuses a package whose program reports another.
11. **DEV-11** The workspace extension installs the Window Component through its `extensionPack`, never through
    `extensionDependencies`, and the Window Component names the workspace extension in its own `extensionPack`, so
    installing either installs both. The build refuses manifests that differ.
12. **DEV-12** A package is made for one target, on a host of that target: `darwin-x64`, `darwin-arm64`, `linux-x64`,
    `linux-arm64`, `win32-x64` and `win32-arm64`. Its manifest names the target, and every binary it carries is of that
    target, as the binary's own header says. It carries `bin/facade` and `bin/facade-mcp`, executable, statically linked
    on Linux; on Windows `bin/facade.exe`, `bin/facade-mcp.exe`, `bin/conpty/conpty.dll` and `bin/conpty/OpenConsole.exe`,
    the ConPTY vendored in `framework/vendor/conpty/`, Microsoft.Windows.Console.ConPTY 1.25.260303002, which the
    third-party notices name. The Window Component's package names no target and carries no binary. vsce 4.1.0, pinned in
    `package.json`, makes both packages.
13. **DEV-13** A release signs the programs, with the variables and secrets of
    [Release environments](#release-environments). On Windows, `--sign` signs every program and library in `bin/`
    without a trusted signature with the publisher's certificate in Azure Artifact Signing, timestamped, and packages
    none that still has no trusted signature. On macOS, both programs are signed with the Developer ID Application
    identity of team `ZTFPV7DVHN`, with the Hardened Runtime and a secure timestamp, and notarized: a signed disk image of
    the two goes to Apple, its ticket is stapled, and Gatekeeper must accept it. A missing Apple secret fails the release.
    Pull-request checks package unsigned.
14. **DEV-14** CI packages `framework/` from source so a pull request tests its own Facade Framework. The
    `framework_source` input of Extension checks accepts `default` or `source`. The default preserves the existing
    signed Extension path, which takes the declared Framework release, and the product-tag callers.
    An explicit `source` request builds and can sign verification packages only when the calling run's `GITHUB_REF`
    names a nonempty `refs/heads/release/` or `refs/heads/integration/` branch. Its checkout ref must be empty, that
    exact branch ref, or that run's forty-digit hexadecimal `GITHUB_SHA`. Every other choice or ref is refused before
    building or signing, without falling back to released programs. Checkout is fixed to that SHA and checked before
    building or signing and before recording package evidence. The existing native receipt binds the checked-out
    revision and tree, target, run and attempt to the final package and program hashes and signature evidence.
    `facade` and `facade-mcp` are built from that source; Windows OpenConsole and conpty remain the vendored ConPTY
    dependency with their existing provenance and verified signatures. These packages do not publish either product.
15. **DEV-15** The Product release workflow releases each product from its own tag, `extension/<version>` or
    `framework/<version>`, in three modes: the tag's push runs `prepare`, and a mode can be run by hand on the tag.
    The build and release tools use the tag's `extension/vscode/package.json` when present, and
    `extension/package.json` for older tags. They read the changelog from the same directory as that manifest.
    - `prepare` builds on the six native runners and signs. An Extension tag needs its section in `CHANGELOG.md` and
      runs the full checks, unless an `Extension checks` run of this repository passed them on the same source tree; a
      Framework tag must point to its release branch head ([REL-18](../../framework/release/process.md#pre-release))
      and builds its programs from the tag's source. The files go on a draft, are downloaded again and
      checked against `SHA256SUMS`, and the draft opens as a Pre-release titled `Facade Extension <version>` or
      `Facade Framework <version>`, without notes. A file already there with other bytes stops it, and a Release with
      only some of its files is completed by re-running the failed `GitHub Pre-release` job, which reuses that run's
      signed files.
    - `mirror` copies the same files to the website ([The website mirror](#the-website-mirror)) and leaves the stable
      Facade Framework as it is.
    - `publish` checks that the owner has written the release's notes and that a Framework tag is reachable from
      `main` ([REL-23](../../framework/release/process.md#acceptance-and-publish)), then mirrors again. For an Extension tag
      it then, after the owner's approval in the `extension-stores` environment, gives VS Code Marketplace and Open VSX
      the Window Component first and then the six packages, refusing a file either store already holds with other
      bytes; waits, up to 15 minutes, until both stores serve every file byte for byte; and makes the tag a stable
      GitHub Release, never GitHub's Latest (`--latest=false`). A Framework tag is promoted (DEV-33).

    `mirror` and `publish` refuse a version older than the product's stable Release. The CI run, the candidate, the
    mirror and the stores carry the same bytes ([ENG-13](../../framework/islands/engineering.md),
    [ENG-30](../../framework/islands/engineering.md)).
16. **DEV-16** Each native job packs the standalone Facade Framework archive of its target,
    `facade-framework-<target>.tar.gz`, or `.zip` for `win32-x64` and `win32-arm64`, from the programs of its package,
    or for a Framework tag from the programs it built and signed, and installs it in a temporary home to check the build
    it reports ([NET-40](../../framework/spec/network.md)). A Framework Release holds the six archives with `install.sh`
    and `install.ps1` from the tag and `facade-framework-version.txt`, which names their build; an Extension Release holds
    the seven VSIXs ([Release files](#release-files)). What the installers do with these files is Facade Framework's
    [install and upgrade](../../framework/spec/network.md#install-and-upgrade).
17. **DEV-17** The versions first published to the stores, before GitHub Releases, are listed in
    `extension/vscode/archive/catalog.json` with their original files and hashes: three platforms before 0.1.1, six from 0.1.1,
    each with the Window Component. `node scripts/release.mjs github --backfill` gives each its Release from those files.

**Promotion to stable**

33. **DEV-33** Publishing a Framework tag makes its build the stable Facade Framework. The workflow checks that the
    website holds every file of the Release with the Release's bytes, writes the Release's `facade-framework-version.txt`
    as the website's marker, reads back the marker, `/install.sh`, `/install.ps1` and the marker again, and only then
    makes the tag a stable GitHub Release and GitHub's Latest; a marker or an installer that differs stops it before
    GitHub changes. It then removes from the website every Framework Release older than the ten newest stable ones;
    GitHub keeps them all. Where the website's marker already names this build, as after an interrupted promotion, a run
    goes on without writing the marker again. To do the same by hand, run from `extension/vscode/`, with
    `CLOUDFLARE_ACCOUNT_ID` and `CLOUDFLARE_API_TOKEN` set,
    `node scripts/release.mjs promote --tag framework/<version> --manifest-digest <sha256> --resume`, where `<sha256>`
    is the digest of the Release's `SHA256SUMS`; it stops where the marker names another build.

#### Localization

18. **DEV-18** Every text a person reads ships in English and eleven languages, `zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`,
    `de`, `ja`, `fr`, `ko`, `tr` and `pl`, in the same change as the code that says it. The manifest says its texts as
    `%key%`, translated in `../l10n/package.nls.<language>.json`; the code says them through `vscode.l10n.t`, translated in
    `../l10n/bundle.l10n.<language>.json`. The build copies the manifest's translations beside each shipped manifest. It builds each language’s settings schema from `media/settings.schema.json` and the help text in `l10n/settings.<language>.json`. The packaged workspace manifest selects the local schema through a translated relative path (CMD-14).
19. **DEV-19** `node scripts/l10n.mjs export` writes the English bundle with exactly the texts the code passes to
    `vscode.l10n.t`, and `node scripts/l10n.mjs check` fails, listing each problem, on a text missing from a language or
    kept after the code dropped it, placeholders that differ from the English, a translated `package.nls` with other keys
    or `code` spans, a `%key%` the manifest uses and `package.nls.json` lacks or the reverse, and an English bundle unlike
    what export writes. It reads the code with the repository's pinned TypeScript and needs no language pack. Every text
    is a literal the tools can read, and no placeholder sits inside other braces, where VS Code would leave it unfilled.
20. **DEV-20** Some words are the same everywhere. Facade Framework, Facade Extension, CLI, YOLO and the CLIs' names stay
    untranslated in every language. Chinese writes Agent, untranslated and capitalized, wherever the English says agent.
    Each language has one word for a worktree, used exactly where the English says worktree, one word for a location,
    and one wording for Resume's and Pin's sessions; a command's title is the same words in the palette, the pickers,
    the buttons and the settings that name it. Logs, and the reasons Facade Framework, the system or a CLI give, keep
    their own words ([WIN-36](../spec/window.md), [EXT-13](../spec/overview.md)).

#### Required checks

21. **DEV-21** Before a change is called done, its author runs from `extension/vscode/`: `npm run compile`, which checks both
    TypeScript projects; `npm test`; `node scripts/l10n.mjs check`; `node --test scripts/release.test.mjs` when the
    release tools changed; the docs check (DEV-23); `npm run bundle`, `npm run package` and `npm run test:package`; and
    the integration suite on the editor version in use, whose version and result the author records. A fix of a bug
    that showed up comes with a test that fails without it ([ENG-17](../../framework/islands/engineering.md)).
22. **DEV-22** The workflow `Extension checks` runs these on every pull request that changes `extension/`, `framework/`,
    `docs/extension/`, its own workflow files or the CI scripts it uses, on six native runners, one for each target. Each
    runs the unit tests, the translation check, the docs check, packaging, the package checks and the integration suite,
    under a virtual display on Linux; Linux runs the release tools' tests, and `linux-x64` also the upgrade from the
    published 0.1.5 and the installed candidate's checks.
23. **DEV-23** The docs check, `python3 -B ci/check_docs.py` from the repository's root, checks that every relative
    link of the docs names a file that exists, and that every rule ID the code cites under `extension/vscode/src`,
    `extension/vscode/scripts`, `extension/vscode/media`, `extension/scripts`, `extension/media`, `extension/test` and `ci` is defined in `docs/extension/`. The extension's workflow runs it
    too. A change to the docs alone runs the docs check, not the code suites.

#### Editor isolation

24. **DEV-24** Every editor a test starts is the official VS Code: the program `VSCODE_EXECUTABLE` names, else macOS's
    standard installation. Its `product.json` must say `dataFolderName` `.vscode` and `applicationName` `code`; any other
    editor, the Facade Code IDE among them, is refused before it starts, as it can load its own agent extension and share
    the person's data.
25. **DEV-25** Every test editor has its own user-data, extensions and shared-data folders and its own Copilot, Codex
    and Claude homes, in a short temporary folder of the run, and VS Code's built-in AI, its agent host and MCP turned
    off, as the agent host would otherwise read the person's homes and run their MCP servers.
26. **DEV-26** A runner removes from its own environment, before any editor starts, every variable an editor, Git or a
    CLI session could pass on: `VSCODE_*` but `VSCODE_EXECUTABLE`, `CLAUDE_*`, `CODEX_*`, `COPILOT_*`, `GEMINI_*`,
    `ANTIGRAVITY_*`, `MUSE_*`, `OPENCODE_*`, `PI_*`, `ANTHROPIC_*`, `OPENAI_*`, `QWEN_*`, `FACADE_*`,
    `ELECTRON_RUN_AS_NODE`, `GIT_ASKPASS` and `SSH_ASKPASS`.
27. **DEV-27** A run ends only the processes it started: those whose command line names a path inside its temporary
    folder, with `pkill -f` on macOS and Linux and with the helper built from `scripts/stop-test-processes.cs` on
    Windows ([ENG-25](../../framework/islands/engineering.md)). The Windows fixture build prepares the helper once
    for the local and remote runners to share.
28. **DEV-28** The product never runs the editor's command line, and nobody runs an installed editor against the
    owner's profile, not even for its version: a test reads the editor's own files instead
    ([ENG-23](../../framework/islands/engineering.md)).

#### CLI isolation

29. **DEV-29** Every unit-test process sets `FACADE_HOME` to a new temporary folder before the first test, and removes
    it as it exits, so no test reaches a person's Facade home ([ENG-21](../../framework/islands/engineering.md)).
30. **DEV-30** The integration suite starts fake CLIs only: every `facade.json` it writes points each CLI it tests at a
    fake and turns off every other entry Facade Framework lists ([SET-6](../../framework/spec/interfaces/settings.md),
    [SET-9](../../framework/spec/interfaces/settings.md); [ENG-24](../../framework/islands/engineering.md)).
31. **DEV-31** `FACADE_IT_ONLY=real-lifecycle`, the one run with a real CLI, runs only when asked, with signed-in
    temporary state. Before any editor opens it refuses a `HOME`, `USERPROFILE`, `FACADE_*` or `VSCODE_*` override, a CLI
    state folder outside the temporary folder, and `FACADE_IT_REAL_HOME=keep`; a credential in the entry it adds is only
    `${env:NAME}` of a variable it passes ([SET-10](../../framework/spec/interfaces/settings.md)), never written to a
    file.

### Why it works this way

- **Public APIs alone.** An extension that uses a proposed API cannot be published to the Marketplace, and an internal
  command can change in any VS Code release; a workbench command a person can bind is as stable as the editor's
  keyboard shortcuts. The one internal the extension uses changes only how two pickers look, and they work without it.
- **Packages made on their own host.** A package's programs are loaded and started where it is built, so only a host
  of the target can check them; a header check catches a binary of another target whatever its name.
- **The released Facade Framework in releases, the source in CI.** A pull request that changes `framework/` must be
  tested with that change; a release must carry exactly the signed build its declared Framework release names.
- **Only a Framework tag becomes GitHub's Latest.** GitHub's Latest Release and the website's marker both name the
  stable Facade Framework, so an Extension Release never takes Latest, and the marker moves only once every file it
  names is on the website.
- **Isolation in the runner, not in a person's habits.** The runners refuse a derived editor, strip inherited
  variables and give each editor its own homes, so a test cannot reach the person's editor, agents or accounts even when
  run from the person's own terminal.

### Not done

- No proposed API, no internal command, no patched editor files (DEV-1).
- No publishing to the stores without the owner, and no notes written by the release tools (DEV-15).
- No real CLI in automated tests ([ENG-24](../../framework/islands/engineering.md)).
- No Python at packaging or run time (DEV-4).

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| DEV-1 | THE extension MUST use only VS Code's public extension API and documented workbench commands a person can bind to a key, AND MUST NOT declare `enabledApiProposals` or run an internal or underscore-prefixed command. | `extension/vscode/package.json` (no `enabledApiProposals`); `extension/vscode/src/host/terminal/agentTerminals.ts` `GROUP_FOCUS`; `extension/vscode/src/host/framework/settings.ts` `openSettingsOf` | none | implemented |
| DEV-2 | WHERE a Quick Pick has its internal `update`, THE extension MAY send it `hideCheckAll` and `alwaysVisible` for Filter Agents and New Agent's Location step, AND MUST work on WHERE `update` is missing or throws; THE extension MUST NOT use any other VS Code internal. | `extension/vscode/src/ui/pickers/location.ts` `nativeLook`, `withVisibleButtons` | `extension/vscode/src/test/pickers.test.ts` `…with the editor's update, Filter Agents has no select-all box and each number is a round badge ending its row…`, `…with the editor's update, the Location step's rows end with a badge of the agents running there…` | implemented |
| DEV-3 | THE workspace extension and THE Window Component MUST declare `engines.vscode` `^1.105.0`, AND THE code MUST compile against `@types/vscode` 1.105.0. | `extension/vscode/package.json` `engines`, `devDependencies`; `extension/vscode/window/package.json` `engines` | none | implemented |
| DEV-4 | WHEN an icon font changes, THE maintainer MUST rebuild it with `scripts/robot-icons.py`, `scripts/agent-icons.py`, `scripts/codicons.py` or `scripts/logo-icon.py` (fontTools 4.60.1, Pillow 11.3.0, skia-pathops 0.9.2) in a temporary environment; packaging and running MUST NOT need Python. | `extension/vscode/scripts/robot-icons.py`; `extension/vscode/scripts/agent-icons.py`; `extension/vscode/scripts/codicons.py`; `extension/vscode/scripts/logo-icon.py` | `extension/vscode/scripts/package.test.mjs` `all built-in terminal logos are packaged native icons with color layers and monochrome outlines…`, `the 16 robots an entry's icon can name are packaged…` | implemented |
| DEV-5 | WHEN the VS Code extension is built from `extension/vscode/`, THE build MUST write only under `extension/vscode/build/`, `extension/bin/` and `extension/.framework-release/`, which Git MUST ignore. | `extension/.gitignore`; `extension/vscode/scripts/build.mjs`, `build-it.mjs`, `package.mjs`, `framework.mjs` | none | implemented |
| DEV-6 | WHEN dependencies are installed for a clean build or CI, THE installation MUST use `npm ci` with Node 24 AND the committed lockfile; a dependency change MUST change `package-lock.json` in the same commit. | `extension/.nvmrc`; `extension/vscode/package-lock.json`; `extension/vscode/scripts/postinstall.mjs`; `.github/workflows/extension-check.yml` | none | implemented |
| DEV-7 | WHEN the build stages the extension, IT MUST copy `README.md` without the one block between `<!-- repository-only:start -->` and `<!-- repository-only:end -->`, whole where it has no marker, MUST fail where the markers are not one start and one end in that order, AND MUST stage the license and the third-party notices. | `extension/vscode/scripts/readme.mjs` `packageReadme`; `extension/vscode/scripts/build.mjs` | `extension/vscode/scripts/package.test.mjs` `README staging preserves all content outside one optional repository block`, `malformed README markers fail instead of silently discarding product content`, `the staged product has usable README links and preserves both product and upstream notices` | implemented |
| DEV-8 | WHEN the shipped extension is built, THE build MUST define `FACADE_TEST_MODE` as false, AND its manifest and bundles MUST hold no test command, test probe or fake CLI; THE integration build MUST be staged apart, in `build/extension-it/`. | `extension/vscode/scripts/build.mjs` (`define`); `extension/vscode/scripts/build-it.mjs`; `extension/vscode/src/ui/catalog.ts` `TEST_COMMANDS` | `extension/vscode/scripts/package.test.mjs` `production manifest and executable bundles include Stop and exclude integration commands and the CLI fixture…`; `extension/vscode/src/test/catalog.test.ts` `the integration build adds only state, selectRow, openAgent and probe, which no manifest lists…`; `extension/vscode/src/test/panel.view.test.ts` `the shipped build answers no probe; the integration build has the page shown answer one…`; `extension/vscode/src/test/webview.test.ts` `…the shipped page has none of the probe's code and answers no probe; the integration build's page does` | implemented |
| DEV-9 | WHEN the extension is packaged, THE packaging MUST refuse a Window Component whose version differs from the workspace extension's, a `facadeFrameworkVersion` other than `framework/Cargo.toml`'s workspace version, Facade Framework programs of another version, AND a `src/base/frameworkProtocol.ts` that is not a copy of `framework/protocol/protocol.ts`. | `extension/scripts/framework.mjs` `checkSources`, `versionProblems`, `protocolProblems`; `extension/vscode/scripts/package.mjs` | `extension/vscode/scripts/package.test.mjs` `the window matches the Extension version and the Framework matches the declared companion version`, `the packaged workspace extension carries its declared Framework build for this host` | implemented |
| DEV-10 | WHEN packaging stages Facade Framework, IT MUST take the programs from where `FACADE_FRAMEWORK_PROGRAMS` says, the declared release by default, MUST refuse a release archive that differs from its `SHA256SUMS` or a program whose signature the host finds invalid, AND MUST refuse a package whose program reports another build than the one recorded. | `extension/scripts/framework.mjs` `stageFramework`; `extension/vscode/scripts/package.mjs` | `extension/vscode/scripts/package.test.mjs` `the packaged workspace extension carries its declared Framework build for this host` | implemented |
| DEV-11 | THE workspace extension MUST name the Window Component in its `extensionPack` AND the Window Component the workspace extension in its own, neither with `extensionDependencies`; IF they differ, THEN the build MUST fail. | `extension/vscode/package.json` `extensionPack`; `extension/vscode/window/package.json` `extensionPack`; `extension/vscode/scripts/build.mjs` | `extension/vscode/scripts/package.test.mjs` `the packaged window dependency runs locally, exports no API and contains no native backend or test driver` | implemented |
| DEV-12 | WHEN a package is made, IT MUST be for the build host's own target, MUST name it in its manifest, MUST carry only binaries of that target by their headers, AND MUST carry `facade` and `facade-mcp` (executable, static on Linux), with `conpty/conpty.dll` and `conpty/OpenConsole.exe` on Windows; THE Window Component's package MUST name no target and carry no binary. | `extension/scripts/native.mjs` `packageTarget`, `nativeProblems`, `binaryTarget`; `extension/scripts/framework.mjs` `programProblems`; `extension/vscode/scripts/package.mjs` | `extension/vscode/scripts/package.test.mjs` `a package is made for this host's target alone…`, `binaries of another target, addons bound to one runtime's ABI, or no binary at all are refused`, `the packaged workspace extension names this host's target and carries that target's binaries alone`, `a package carries framework's programs, executable on Unix, static on Linux, and with ConPTY on Windows…` | implemented |
| DEV-13 | WHEN a release packages Windows programs, IT MUST sign each one without a trusted signature with the publisher's Artifact Signing certificate, timestamped, AND MUST package none still unsigned; WHEN it packages macOS programs, IT MUST sign them with Developer ID of team `ZTFPV7DVHN` with the Hardened Runtime AND notarize them. | `extension/vscode/scripts/sign.mjs` `createSigner`, `signFolder`; `extension/vscode/scripts/sign-macos.mjs`; `extension/vscode/scripts/package.mjs`; `.github/workflows/extension-check.yml` (`extension-signing`) | `extension/vscode/scripts/release.test.mjs` `macOS release preflight names missing credentials and keeps provided secrets out of child environments`, `macOS release accepts only a completed Apple notarization submission` | implemented |
| DEV-14 | WHEN CI packages the extension for testing, IT MUST build `framework/` from source; WITH the default source choice, signed Extension packages MUST retain the declared-release selection and product-tag callers MUST retain their existing behavior. WHEN dispatch or a reusable call requests explicit source verification, THE workflow MUST accept only a nonempty release or integration branch context and an empty, identical full branch or identical forty-digit hexadecimal run SHA checkout ref, MUST refuse other choices and refs before building or signing, MUST check out the fixed run SHA and verify HEAD before building or signing and before recording package evidence, AND MUST bind the actual revision, tree, target and attempt to the package and program hashes and existing signature receipts without publishing. | `.github/workflows/extension-check.yml` (`FACADE_FRAMEWORK_PROGRAMS`, source selection and checkout checks); `extension/vscode/scripts/native-package-evidence.mjs` | `ci/test_extension_source.py`; `extension/vscode/scripts/release.test.mjs` `the candidate verifier requires every native target and the tested bytes for this source and attempt` | implemented |
| DEV-15 | WHEN a product tag is released, THE workflow MUST use the client layout in that tag and MUST prepare a Pre-release without notes from the verified files of the six native runners, MUST mirror the same files, AND MUST publish only after the owner wrote the notes and approved; WHEN it publishes an Extension tag, IT MUST give the stores the Window Component first, MUST refuse a store file with other bytes, MUST wait until both stores serve every file byte for byte, AND MUST then make the Release stable without making it GitHub's Latest. | `.github/workflows/extension-release.yml`; `extension/vscode/scripts/release.mjs` `releaseRun`, `stores`, `promoteRun` | `extension/vscode/scripts/release.test.mjs` `a Pre-release starts without notes, and publishing needs the owner's notes and keeps them`, `each product prepares, mirrors and promotes only its own verified assets`, `the stores get the Window Component before the packages that install it`, `stores refuse wrong existing bytes before uploading any missing package`, `an Extension tag without its changelog section prepares nothing`, `retrying the Pre-release job keeps the original package attempt and bytes` | implemented |
| DEV-16 | WHEN CI packages a target, IT MUST pack the standalone Facade Framework archive `facade-framework-<target>.tar.gz`, or `.zip` on Windows, from the package's programs or a Framework tag's own, AND MUST install it in a temporary home to check its build; WHEN a tag is prepared, ITS Release MUST hold exactly the files of its row in [Release files](#release-files). | `.github/workflows/extension-check.yml` ("Pack framework from the native VSIX", "Pack the standalone Framework archive", "Install the local framework archive"); `framework/scripts/package-framework.mjs` `frameworkArchive`; `extension/vscode/scripts/release.mjs` `releaseFiles`, `taggedInstallers` | `extension/vscode/scripts/release.test.mjs` `each product prepares, mirrors and promotes only its own verified assets`, `a standalone release requires its complete native, editor and installation asset set`, `the published BUILD marker is committed by the release tag` | implemented |
| DEV-17 | THE catalog `extension/vscode/archive/catalog.json` MUST list each version first published to the stores with its original files and hashes, three platforms before 0.1.1 and six from 0.1.1, each with the Window Component; `release.mjs github --backfill` MUST release each from those files. | `extension/vscode/archive/catalog.json`; `extension/vscode/scripts/release.mjs` | `extension/vscode/scripts/release.test.mjs` `the catalog of store-first versions keeps one original file per platform and the Window Component`, `releases from 0.1.1 carry six native packages, earlier ones their original three` | implemented |
| DEV-18 | WHEN a change adds or changes a text a person reads, THE same change MUST translate it into the eleven languages, the manifest's through `%key%` and `package.nls.<language>.json`, the code's through `vscode.l10n.t` and `bundle.l10n.<language>.json`, and the settings schema’s help through `settings.<language>.json` (CMD-14). | `extension/vscode/scripts/l10n.mjs` `LOCALES`; `extension/vscode/scripts/build.mjs` | `extension/vscode/src/test/l10n.test.ts` `the repository passes \`node scripts/l10n.mjs check\`: keys, placeholders and manifest strings complete in all languages` | implemented |
| DEV-19 | THE command `l10n.mjs export` MUST write exactly the texts the code passes to `vscode.l10n.t`, AND `l10n.mjs check` MUST fail on a missing or obsolete text, other placeholders, other `package.nls` keys or code spans, missing or obsolete settings help or altered code spans there, an unmatched `%key%`, an English bundle unlike export's, a computed text, or a placeholder inside other braces. | `extension/vscode/scripts/l10n.mjs` `collect`, `check`, `exportBundle` | `extension/vscode/src/test/l10n.test.ts` `no runtime text holds a placeholder inside other braces…`, `a translated bundle missing a text, or keeping an obsolete one`, `a translation whose placeholders differ from its English`, `a translated package.nls with other keys than the English, or other \`code\` spans`, `a %key% the manifest uses that package.nls.json lacks, and a key it never uses`, `an English bundle unlike what export writes, which export then fixes`, `a message the code computes, which neither check nor export can read` | implemented |
| DEV-20 | THE translations MUST keep Facade Framework, Facade Extension, CLI, YOLO and the CLIs' names untranslated, MUST write Agent capitalized in Chinese, AND MUST use one word each for worktree and location, one wording for Resume's and Pin's sessions, and one title per command. A translated dialog MUST use the same wording for an action as the button it refers to. | `extension/l10n/`; `extension/vscode/src/test/l10n.test.ts` `NAMES` | `extension/vscode/src/test/l10n.test.ts` `the product names, CLI, YOLO and the CLIs' names stay as they are in every language`, `Chinese says agent, untranslated, wherever the English does`, `Chinese writes that English word as Agent, capitalized…`, `a worktree is called by its language's word for it exactly where the English says worktree…`, `a working location is called by one word in each language…`, `Resume and Pin use the same session terminology in each language`, `a command's title is the same words in the palette, its pickers, buttons and the settings that name it…`, `PICK-47, PICK-48: machine actions name their buttons…` | implemented |
| DEV-21 | WHEN a change is called done, ITS author MUST have run the compile, the unit tests, the translation check, the release tools' tests where they changed, the docs check, bundling, packaging, the package checks and the integration suite, AND MUST record the editor version and the results. | `extension/vscode/package.json` `scripts` | none | implemented |
| DEV-22 | WHEN a pull request changes `extension/`, `framework/`, `docs/extension/` or the extension's workflows, THE workflow `Extension checks` MUST run the checks of DEV-21 on the six targets' native runners. | `.github/workflows/extension-check.yml` `verify` | none | implemented |
| DEV-23 | THE docs check MUST fail on a relative link under `docs/` that names no file, AND on a rule ID cited under `extension/vscode/src`, `extension/vscode/scripts`, `extension/vscode/media`, `extension/scripts`, `extension/media`, `extension/test` or `ci` that `docs/extension/` does not define; WHEN only docs change, THE author MUST run it alone. | `ci/check_docs.py`; `.github/workflows/extension-check.yml` | `ci/test_docs.py` | implemented |
| DEV-24 | WHEN a test starts an editor, THE runner MUST use the official VS Code that `VSCODE_EXECUTABLE` names, else macOS's standard installation, AND MUST refuse an editor whose `product.json` does not say `dataFolderName` `.vscode` and `applicationName` `code`. | `extension/vscode/src/test/integration/editors.ts` `officialEditor`, `officialProducts` | `extension/vscode/src/test/integration/editors.test.ts` `reads the pinned version from a …` | implemented |
| DEV-25 | WHEN a test starts an editor, THE runner MUST give it its own user-data, extensions and shared-data folders and its own Copilot, Codex and Claude homes in the run's temporary folder, AND MUST turn VS Code's built-in AI, agent host and MCP off. | `extension/vscode/src/test/integration/editors.ts` `editorProfile`, `NO_EDITOR_AI` | none | implemented |
| DEV-26 | BEFORE a runner starts an editor, IT MUST remove from its environment every variable of an editor, Git or CLI session that `sanitizedEnvironment` names. | `extension/vscode/src/test/integration/editors.ts` `sanitizedEnvironment` | none | implemented |
| DEV-27 | WHEN a run cleans up, IT MUST end only processes whose command line names a path inside its temporary folder. | `extension/vscode/src/test/integration/editors.ts` `testProcessCleanup`, `endEditors`; `extension/vscode/scripts/stop-test-processes.cs` | `extension/vscode/src/test/editors.test.ts` `ends both the retained application and its second launcher, including a process ignoring TERM, without touching another process` | implemented |
| DEV-28 | THE product code MUST NOT run the editor's command line, AND a test MUST NOT run an installed editor against the owner's profile. | `extension/vscode/src` (no editor command line); `extension/vscode/src/test/integration/editors.ts` `editorBuildCommit` | none | implemented |
| DEV-29 | WHEN a unit-test process starts, IT MUST set `FACADE_HOME` to a new temporary folder before the first test AND remove it at exit. | `extension/vscode/src/test/setup.ts`; `extension/vscode/package.json` `scripts.test` (`--require`) | none | implemented |
| DEV-30 | WHEN the integration suite writes a `facade.json`, IT MUST point each CLI it tests at a fake AND turn off every other entry Facade Framework lists. | `extension/vscode/src/test/integration/run.ts` `facadeSettings`, `alone`; `extension/vscode/src/test/integration/editors.ts` `frameworkClis`; `extension/vscode/src/test/integration/remote.ts` `facadeSettings` | none | implemented |
| DEV-31 | WHEN `FACADE_IT_ONLY` is `real-lifecycle`, THE runner MUST refuse a `HOME`, `USERPROFILE`, `FACADE_*` or `VSCODE_*` override, a CLI state folder outside the temporary folder and `FACADE_IT_REAL_HOME=keep` before an editor opens, AND MUST take a credential only as `${env:NAME}` of a passed variable. | `extension/vscode/src/test/integration/probeState.ts` `probeEnvironment`, `assertTemporaryState`; `extension/vscode/src/test/integration/run.ts` `main` | `extension/vscode/src/test/probeState.test.ts` `the old home escape and host profile overrides fail before starting any editor`, `temporary state and credentials pass without being copied to disk; malformed values fail` | implemented |
| DEV-33 | WHEN a Framework tag is published, THE workflow MUST find every file of its Release on the website with the Release's bytes, MUST write its `facade-framework-version.txt` as the website's marker AND read back the marker and both installers before it makes the tag GitHub's Latest, MUST stop before GitHub changes WHERE one differs, AND MUST then remove from the website every Framework Release older than the ten newest stable ones. | `extension/vscode/scripts/release.mjs` `promoteRun`, `checkPromotion`; `extension/vscode/scripts/release-mirror.mjs` `publishMirror`, `pruneMirror`; `.github/release-mirror/worker.mjs` | `extension/vscode/scripts/release.test.mjs` `the official installer switches to a mirrored release after every asset is verified`, `release promotion checks the accepted source and bytes before switching stable`, `partial promotion resumes the same pin and refuses a competing marker`, `website retention keeps ten formal releases and an unpublished candidate` | implemented |

### Commands

Run them from `extension/vscode/`, with Node 24.

| Command | What it does |
| --- | --- |
| `npm ci` | Installs the locked dependencies (DEV-6) |
| `npm run compile` | Removes `build/out/`, then compiles the code and tests (`tsc -p ./`), the page (`tsc -p ./src/webview`) and the fake CLI (`tsc -p tsconfig.fixture.json`) |
| `npm run bundle` | Assembles `build/extension/` and `build/window/` with the three bundles (DEV-7, [ISL-14](architecture.md)); `npm run watch` rebuilds on change |
| `npm run package` | The production build, Facade Framework's programs (DEV-10), then both VSIXs into `build/vsix/`, read back and checked (DEV-12); `-- --target <target>` names the host's target, `--sign` signs Windows programs, `--sign-macos <receipt>` signs and notarizes macOS ones |
| `npm run test:package` | The package checks of `scripts/package.test.mjs`, on the VSIXs `npm run package` made |
| `node --test scripts/release.test.mjs` | The release tools' tests, with a disposable release transport |
| `node scripts/l10n.mjs check`, `export` | The translation check and the English bundle (DEV-19) |
| `node ../scripts/framework.mjs [--target <triple>]` | Stages Facade Framework's programs in `../bin/` alone |
| `node scripts/release.mjs version <product>/<version>` | Changes one product's manifests and lockfile (DEV-9) |

The test commands are in [testing](../quality/testing.md).

### Scripts

| Script | What it does |
| --- | --- |
| `scripts/build.mjs` | The shipped stages and the three bundles; `--production` minifies, `--watch` rebuilds |
| `scripts/build-it.mjs` | The integration suite's extension in `build/extension-it/`, in test mode, with Facade Framework's programs; `--framework-package` with `--framework-package-evidence-sha256` takes them from a verified package artifact |
| `scripts/package.mjs` | Packaging (DEV-9 to DEV-13) |
| `../scripts/framework.mjs` | Where Facade Framework's programs come from, and what packaging checks of them (DEV-9, DEV-10) |
| `../scripts/native.mjs` | A package's target and its binaries' targets, read from their headers (DEV-12) |
| `scripts/sign.mjs`, `scripts/sign-macos.mjs` | Windows Artifact Signing; macOS Developer ID signing and notarization (DEV-13) |
| `scripts/release.mjs` | The release modes and the backfill (DEV-15 to DEV-17, DEV-33); `release-assets.mjs`, `release-mirror.mjs` (the website mirror), `native-package-evidence.mjs`, `release-native-evidence.mjs` and `release-fixture-evidence.mjs` are its parts |
| `scripts/editor-framework-package.mjs` | Reads a verified native package's Facade Framework programs for the integration build |
| `scripts/l10n.mjs` | Translation export and check (DEV-19) |
| `scripts/readme.mjs` | The staged README (DEV-7) |
| `scripts/postinstall.mjs` | Makes node-pty's `spawn-helper` executable after an install (DEV-6) |
| `scripts/robot-icons.py`, `scripts/agent-icons.py`, `scripts/codicons.py`, `scripts/logo-icon.py` | The icon fonts (DEV-4) |
| `scripts/test-agent-icons.mjs` | Opens a tab for each logo and robot in an isolated VS Code, to look at the icons |
| `scripts/stop-test-processes.cs` | Ends a Windows run's own processes. `scripts/build-it.mjs` builds it with the test fixtures (DEV-27) |

### Release files

A Release is titled `Facade Extension <version>` or `Facade Framework <version>`, and a prepared one holds exactly
these files (DEV-16):

| Release | Files |
| --- | --- |
| `extension/<version>` | `facadecode-<target>-<version>.vsix` for each of the six targets; `facadecode-window-<version>.vsix`, as the `linux-x64` job made it; `release-candidate.json`; `SHA256SUMS` |
| `framework/<version>` | `facade-framework-<target>.tar.gz` for `darwin-x64`, `darwin-arm64`, `linux-x64` and `linux-arm64`; `facade-framework-win32-x64.zip` and `facade-framework-win32-arm64.zip`; `install.sh` and `install.ps1` as the tag has them in `framework/`; `facade-framework-version.txt`, the build of the programs; `release-candidate.json`; `SHA256SUMS` |
| `extension/0.1.6` from before each product had its own tag | The files of both rows above in one Release |
| A version first published to the stores (DEV-17) | Its original VSIXs and `SHA256SUMS` |

`release-candidate.json` records the tag, the source commit and tree, the workflow run and attempt that packaged the
files, each file's SHA-256, and the programs' Windows signatures and macOS notarization. `SHA256SUMS` lists every
other file as `sha256sum -c` reads it.

### The website mirror

| Path on `facadecode.com` | Serves |
| --- | --- |
| `/releases/extension/<version>/<file>` | The files of the Release `extension/<version>` |
| `/releases/framework/<version>/<file>` | The files of the Release `framework/<version>` |
| `/releases/<version>/<file>` | The files of a Release from before each product had its own tag, such as the combined `extension/0.1.6` |
| `/facade-framework-version.txt` | The marker: the build of the stable Facade Framework (DEV-33) |
| `/install.sh`, `/install.ps1` | The marker's build's installers: from `/releases/framework/<version>/`, or from `/releases/<version>/` where the build has no `framework.` |

The files are in the Cloudflare R2 bucket `facadecode-releases`. The Worker `facadecode-release-mirror`,
`.github/release-mirror/worker.mjs`, serves them on the routes of `wrangler.jsonc`, to `GET` and `HEAD` alone: a
versioned file is cached for a year as immutable, the marker and the installers never, and a path it does not know, or
an installer while the marker names no build, is a `404`. No workflow deploys the Worker: the Cloudflare account's owner
creates the bucket and deploys `.github/release-mirror/` with Wrangler. The release tools write, list and remove the
bucket's files through Cloudflare's R2 API and read each one back through the website; a file the website already
serves with other bytes than the Release's stops the release.

### Release environments

| Environment | Jobs | Variables and secrets |
| --- | --- | --- |
| `extension-signing` | The Windows jobs of a run that signs, such as a release (DEV-13) | The variables `AZURE_CLIENT_ID` and `AZURE_TENANT_ID`: the identity Azure trusts to sign with Artifact Signing |
| none | A release's macOS packaging jobs (DEV-13) | The secrets `APPLE_SIGNING_CERTIFICATE_P12_BASE64`, the Developer ID Application identity with its private key, and `APPLE_SIGNING_CERTIFICATE_PASSWORD`, its password; `APPLE_NOTARY_KEY_P8_BASE64`, the App Store Connect API key, with `APPLE_NOTARY_KEY_ID` and `APPLE_NOTARY_ISSUER_ID` |
| `extension-mirror` | `Website release mirror` and `Promote the verified stable release` | The variable `CLOUDFLARE_ACCOUNT_ID` and the secret `CLOUDFLARE_API_TOKEN`, a token for the bucket's files |
| `extension-stores` | `VS Code Marketplace and Open VSX`, after the owner's approval | The secrets `VSCE_PAT` and `OVSX_PAT`, with which it publishes through `@vscode/vsce@4.1.0` and `ovsx@1.3.0` |

### Retired rule IDs

Until 0.1.6, Facade Framework's code and docs cited rule IDs of the extension's documents that 0.1.5 had. Those
documents are gone, and the citations now name the rules that cover them. The table stays as the key to older
commits, pull requests and issues: each ID below means the rule that covers it now. `CONFIGURATION-3` and
`CONFIGURATION-4` appeared only in lists, as `CONFIGURATION-2, 3` and `CONFIGURATION-1.4, 2, 3, 4`.

| Old ID | Cited in before 0.1.6 | Covered now by |
| --- | --- | --- |
| CONFIGURATION-1 | `framework/crates/base/src/settings.rs` | [SET-1](../../framework/spec/interfaces/settings.md) to SET-5 |
| CONFIGURATION-1.3 | `framework/crates/base/src/settings.rs` (`TEMPLATE`) | [SET-2](../../framework/spec/interfaces/settings.md) |
| CONFIGURATION-1.4 | `framework/crates/base/src/settings.rs`; `framework/tests/tests/configuration.rs`, `yolo.rs` | [SET-4](../../framework/spec/interfaces/settings.md), [SEC-1](../../framework/spec/security.md), [START-14](../../framework/spec/startup.md), [LIFE-9](../../framework/spec/lifecycle.md) |
| CONFIGURATION-2 | `framework/crates/base/src/settings.rs`; `framework/crates/daemon/src/control/launch/mod.rs`; `framework/crates/kernel/src/interface/entries.rs`; `framework/tests/tests/configuration.rs` | [SET-6](../../framework/spec/interfaces/settings.md) to SET-9 |
| CONFIGURATION-3 | `framework/crates/daemon/src/control/launch/mod.rs`; `framework/tests/tests/configuration.rs` | [SET-10](../../framework/spec/interfaces/settings.md) to SET-12, SET-16 |
| CONFIGURATION-4 | `framework/tests/tests/configuration.rs` | [SET-5](../../framework/spec/interfaces/settings.md), SET-9, [SEC-45](../../framework/spec/security.md) |
| CONFIGURATION-2.1 | `framework/crates/base/src/model/agent.rs`, `settings.rs`; `framework/crates/kernel/src/interface/entries.rs`; `framework/protocol/protocol.schema.json`, `protocol.ts`; `framework/tests/tests/configuration.rs`; `docs/framework/spec/interfaces/daemon-api-types.md` | [SET-6](../../framework/spec/interfaces/settings.md), SET-8, SET-17 |
| CONFIGURATION-2.2 | `framework/crates/base/src/platform/programs/mod.rs`, `programs/windows.rs`; `framework/crates/daemon/src/control/launch/mod.rs`; `framework/crates/kernel/src/interface/entries.rs`; `framework/tests/tests/configuration.rs` | [SET-7](../../framework/spec/interfaces/settings.md), SET-9, SET-13, SET-14 |
| CONFIGURATION-2.3 | `framework/crates/kernel/src/interface/entries.rs` | [SET-6](../../framework/spec/interfaces/settings.md), [START-24](../../framework/spec/startup.md) |
| CONFIGURATION-2.4 | `framework/crates/kernel/src/interface/entries.rs` | [SET-7](../../framework/spec/interfaces/settings.md), [SEC-45](../../framework/spec/security.md); how an icon shows: [VIEW-15](../spec/panel.md) |
| CONFIGURATION-3.1 | `framework/crates/kernel/src/interface/arguments.rs` | [SET-11](../../framework/spec/interfaces/settings.md) |
| CONFIGURATION-3.2 | `framework/crates/kernel/src/interface/entries.rs`; `framework/tests/tests/configuration.rs` | [SET-10](../../framework/spec/interfaces/settings.md) |
| CONFIGURATION-3.3 | `framework/crates/kernel/src/interface/arguments.rs`, `entries.rs`; `framework/tests/tests/configuration.rs` | [SET-12](../../framework/spec/interfaces/settings.md) |
| CONFIGURATION-3.4 | `framework/crates/daemon/src/control/launch/mod.rs`, `control/start.rs`; `framework/tests/tests/configuration.rs` | [SET-16](../../framework/spec/interfaces/settings.md), [LIFE-25](../../framework/spec/lifecycle.md) |
| CONFIGURATION-4.1 | `framework/crates/base/src/settings.rs`; `framework/crates/daemon/src/control/launch/mod.rs`; `framework/crates/kernel/src/interface/arguments.rs`, `entries.rs`; `framework/tests/tests/configuration.rs`, `yolo.rs` | [SET-5](../../framework/spec/interfaces/settings.md), SET-9, SET-13, SET-17, [SEC-45](../../framework/spec/security.md) |
| CLIS-1.2 | `framework/crates/base/src/platform/programs/windows.rs` | [START-22](../../framework/spec/startup.md), [SET-13](../../framework/spec/interfaces/settings.md) |
| CLIS-1.3 | `framework/tests/tests/yolo.rs` | [SEC-2](../../framework/spec/security.md), [START-11](../../framework/spec/startup.md) |
| CLIS-1.4 | `framework/crates/base/src/model/agent.rs`; `framework/crates/kernel/src/interface/arguments.rs`, `entries.rs`, `mod.rs`; `framework/protocol/protocol.schema.json`; `framework/tests/tests/configuration.rs`; `docs/framework/spec/interfaces/daemon-api-types.md` | [SET-12](../../framework/spec/interfaces/settings.md); Muse Code's effort [START-30](../../framework/spec/startup.md) |
| CLIS-2.1 | `framework/crates/kernel/src/runtime/agent/typist/mod.rs`; `framework/crates/drivers/src/lib.rs` | [MSG-34](../../framework/spec/messaging.md); Windows console typing MSG-33 |
| CLIS-2.3 | `framework/crates/base/src/model/terminal.rs` (`display_line`) | None: no Framework rule covers the one-line display of untrusted text |
| CLIS-3.1 | `framework/crates/kernel/src/interface/arguments.rs`; `framework/crates/drivers/tests/launch.rs`, `lib.rs`; `framework/tests/tests/configuration.rs` | [SET-11](../../framework/spec/interfaces/settings.md); Antigravity's `-settings` [START-28](../../framework/spec/startup.md) |
| CLIS-3.3 | `framework/crates/kernel/src/runtime/agent/actor/start.rs`; `framework/tests/tests/yolo.rs` | [START-12](../../framework/spec/startup.md), START-13, [SEC-4](../../framework/spec/security.md) |
| CLIS-3.4 | `framework/crates/drivers/tests/launch.rs`; `framework/tests/tests/configuration.rs` | [START-28](../../framework/spec/startup.md) |
| CLIS-4.2 | `framework/crates/daemon/src/control/start.rs`; `framework/tests/tests/configuration.rs` | [DAPI-20](../../framework/spec/interfaces/daemon-api.md), [LIFE-34](../../framework/spec/lifecycle.md), LIFE-35 |
| MCP-1.1 | `framework/tests/tests/reliability.rs`; `docs/framework/spec/interfaces/mcp.md` | [MCP-7](../../framework/spec/interfaces/mcp.md), [MSG-4](../../framework/spec/messaging.md), [DAPI-28](../../framework/spec/interfaces/daemon-api.md) |
| MCP-1.2 | `framework/crates/daemon/src/access/mcp/lines.rs`; `framework/tests/tests/reliability.rs`; `docs/framework/spec/interfaces/mcp.md` | [MCP-6](../../framework/spec/interfaces/mcp.md) |
| MCP-1.3 | `framework/tests/tests/reliability.rs`; `docs/framework/spec/interfaces/mcp.md` | [MCP-11](../../framework/spec/interfaces/mcp.md), MCP-15 |
| MCP-3.1 | `framework/tests/tests/yolo.rs` | [MCP-16](../../framework/spec/interfaces/mcp.md), [SEC-8](../../framework/spec/security.md) |
| RULES-1.2 | `framework/crates/daemon/src/bus/messages/outcome.rs`, `bus/messages/mod.rs`; `framework/tests/tests/reliability.rs` | [MSG-1](../../framework/spec/messaging.md), MSG-18 to MSG-21, MSG-23, [MCP-11](../../framework/spec/interfaces/mcp.md) |
| RULES-2.2 | `framework/tests/tests/yolo.rs` | [LIFE-1](../../framework/spec/lifecycle.md), LIFE-2, LIFE-29 |
| RULES-2.3 | `framework/crates/daemon/src/network/lookup.rs` | [LIFE-3](../../framework/spec/lifecycle.md) to LIFE-8, [DAPI-10](../../framework/spec/interfaces/daemon-api.md), DAPI-11 |
| RULES-4.2 | `framework/crates/daemon/src/control/start.rs`; `framework/tests/tests/yolo.rs` | [LIFE-24](../../framework/spec/lifecycle.md), LIFE-25, [SET-16](../../framework/spec/interfaces/settings.md) |
| RULES-4.3 | `framework/crates/base/src/settings.rs`; `framework/crates/daemon/src/network/lookup.rs`; `framework/tests/tests/yolo.rs`; `docs/framework/spec/interfaces/settings.md` | [SEC-1](../../framework/spec/security.md), SEC-8, [MCP-16](../../framework/spec/interfaces/mcp.md) |
| RULES-5.2 | `framework/tests/tests/reliability.rs` | [MSG-21](../../framework/spec/messaging.md), [LIFE-35](../../framework/spec/lifecycle.md) |
| RULES-5.3 | `framework/crates/daemon/src/bus/messages/mod.rs` | [MSG-9](../../framework/spec/messaging.md), [STORE-12](../../framework/spec/interfaces/storage.md) |
| COLLABORATION-2.2 | `framework/crates/kernel/src/runtime/agent/actor/start.rs`; `framework/crates/drivers/src/lib.rs` | [START-42](../../framework/spec/startup.md), START-47 |
| COLLABORATION-4.2 | The daemon's MCP result files, removed in Facade Framework 0.1.2 | [LIFE-46](../../framework/spec/lifecycle.md) |
| LIFECYCLE-2.1 | `framework/crates/base/src/settings.rs`; `framework/crates/daemon/src/control/launch/mod.rs`, `control/start.rs`; `framework/tests/tests/configuration.rs` | [LIFE-9](../../framework/spec/lifecycle.md), LIFE-19 |
| WORKTREES-2.2 | `framework/crates/daemon/src/control/locations/worktrees.rs` | [LIFE-34](../../framework/spec/lifecycle.md) |
| WORKTREES-4.2 | `framework/crates/daemon/src/control/locations/worktrees.rs` | [LIFE-34](../../framework/spec/lifecycle.md); the Git environment and its timeouts: none |

VIEW-24, a card's own word for a turn that ended out of sight, went in 0.1.8 ([FE-7](../changes/0.1.8.md#fe-7)). Such a
card says what an idle agent's says ([VIEW-22](../spec/panel.md)).


### Invariants

- Only public editor APIs and bindable workbench commands, with the Quick Pick's `update` as the one internal (DEV-1,
  DEV-2).
- The two components always have one version; a package always carries the declared Facade Framework build for its own
  target (DEV-9 to DEV-12).
- No test reaches the person's editor profile, Facade home, CLIs or accounts (DEV-24 to DEV-31).

### Change guide

- **The code and a rule disagree.** Fix the code, or amend the rule that owns the behavior first, then what cites it,
  then the code.
- **A changed behavior.** Its rule says what the code does now. Keep the reason, commits and verification in the
  [Extension change register](../changes/README.md).
- **A new text a person reads.** Say it through `vscode.l10n.t` or a manifest `%key%`, run `node scripts/l10n.mjs
  export`, translate it into the eleven languages, and run the check (DEV-18, DEV-19).
- **A new dependency.** `npm install` it, review the lockfile in the same commit, and check that the bundle still loads
  alone and the package still holds no unbundled module (DEV-6, [ISL-14](architecture.md)).
- **A new workbench command or editor API.** Only a public API or a command a person can bind; a newer API than 1.105
  raises the minimum in both manifests and the `@types/vscode` pin together (DEV-1, DEV-3).
- **A new target, program or release file.** Change `../scripts/native.mjs`, `../scripts/framework.mjs`, the package checks, the CI
  matrix and the release tools together, and [Release files](#release-files). A new ConPTY in `framework/vendor/conpty/`
  changes the third-party notices and their package check with it.
- **A change to the website mirror.** Deploy `.github/release-mirror/` before a release relies on it
  ([The website mirror](#the-website-mirror)).
- **A new script or check.** Name it in [Scripts](#scripts) and, if it enforces a rule, in that rule's Implementation.
- **A changed test runner or fixture.** Keep DEV-24 to DEV-31: a new editor gets its profile from `editorProfile`, a new
  CLI entry a fake.

### Pitfalls

- **An unsigned Windows program.** Microsoft Defender quarantined an unsigned `facade.exe` as
  `Trojan:Win32/Bearfoos.A!ml`, which ended the running Facade Framework and every agent with it, and Smart App Control
  refuses an unsigned program; releases sign every program (DEV-13).
- **VS Code's agent host in a test editor.** Without its own homes and its AI turned off, a test editor's agent host
  reads the person's Copilot, Codex and Claude homes and runs the MCP servers configured there (DEV-25).
- **The Facade Code IDE as a test editor.** It loads its own agent extension and can share the person's data folder;
  the runners refuse it (DEV-24).
- **A built-in nobody turned off.** An integration run whose `facade.json` turned off only the six built-ins the tests
  know started the person's installed Devin, which Facade Framework knows too (DEV-30).

### Inconsistencies and open questions

- **Process rules without a check.** DEV-1, DEV-3, DEV-5, DEV-6, DEV-14, DEV-21, DEV-25, DEV-26 and DEV-28 are kept by
  review; no test checks them. DEV-1 could be checked by a test that lists every command the production code runs.
