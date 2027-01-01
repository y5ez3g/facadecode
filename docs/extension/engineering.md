# Extension engineering

Use DEV to check build, packaging, localization and isolation constraints. See [testing](quality/testing.md)
for commands and [architecture](architecture.md) for ownership.

The [Framework engineering rules](../framework/engineering.md) apply as listed below.
See [acceptance](quality/acceptance.md) for checks on the installed packages.

## JetBrains client

The editor API, Window Component, VSIX and publishing rules below refer to VS Code.
For the Kotlin plugin use the [project and UI rules](spec/jetbrains/rules.md), the
[island page](islands/jetbrains.md) and the [Gradle checks](quality/testing.md#jetbrains). A tag `jetbrains/<version>`
releases a trial version (JB-44).
Both clients use isolated homes, fake CLIs and dedicated test editor profiles. Each loads the same
Framework release using the staging tools in `extension/scripts/`. Run builds that stage programs into
one checkout's `extension/bin/` sequentially.

## Rules

### Facade Framework's rules that hold here

| Topic | Rule | For the extension |
| --- | --- | --- |
| Product principles | ENG-1 | The owner's principles decide every trade-off: the normal path first, no complexity for a problem nobody has seen |
| History | ENG-2, ENG-4, ENG-27 | One commit per island in a straight line; a title such as `panel: …`, `extension tests: …` or `docs/extension: …`; no `git stash`. A change to behavior cites the IDs of the rules it implements or changes |
| Islands | ENG-5 | The bar raiser checks a freeze and a delivery against ISL-1 to ISL-11, which `npm test` also runs |
| Compatibility | ENG-8, ENG-9 | The extension's contracts are its use of the Daemon API (CALL-1 to CALL-14), the files of its extension folder (DATA-1 to DATA-12) and the upgrade from 0.1.5 (WIN-22) |
| Docs and working files | ENG-10 to ENG-12 | A change to behavior changes its rule in `docs/extension/` in the same change; working files stay in `docs/plans/<feature>/` |
| Release | ENG-13, ENG-30 | The release workflow of DEV-15, DEV-16 and DEV-33, for both products; only the owner approves publishing |
| Tests | ENG-16 to ENG-18, ENG-21, ENG-22 | No new tests while code is written; unit tests change with the code; boundary cases move with their interface; temporary homes; a failing test run again alone |
| Safety | ENG-23 to ENG-25 | Nobody touches the owner's `~/.facade`, editor windows or agents; real CLIs only in isolated state; end only the processes a run started |

Use the shared release workflow with separate tags for Framework and Extension (DEV-15, DEV-16).

### Editor APIs

| ID | Rule |
| --- | --- |
| DEV-1 | THE extension MUST use only VS Code's public extension API and documented workbench commands a person can bind to a key, AND MUST NOT declare `enabledApiProposals` or run an internal or underscore-prefixed command. |
| DEV-2 | WHERE a Quick Pick has its internal `update`, THE extension MAY send it `hideCheckAll` and `alwaysVisible` for Filter Agents and New Agent's Location step, AND MUST work on WHERE `update` is missing or throws; THE extension MUST NOT use any other VS Code internal. |
| DEV-3 | THE workspace extension and THE Window Component MUST declare `engines.vscode` `^1.105.0`, AND THE code MUST compile against `@types/vscode` 1.105.0. |
| DEV-4 | WHEN an icon font changes, THE maintainer MUST rebuild it with `scripts/robot-icons.py`, `scripts/agent-icons.py`, `scripts/codicons.py` or `scripts/logo-icon.py` (fontTools 4.60.1, Pillow 11.3.0, skia-pathops 0.9.2) in a temporary environment; packaging and running MUST NOT need Python. |

### Layout and build

| ID | Rule |
| --- | --- |
| DEV-5 | WHEN the VS Code extension is built from `extension/vscode/`, THE build MUST write only under `extension/vscode/build/`, `extension/bin/` and `extension/.framework-release/`, which Git MUST ignore. |
| DEV-6 | WHEN dependencies are installed for a clean build or CI, THE installation MUST use `npm ci` with Node 24 AND the committed lockfile; a dependency change MUST change `package-lock.json` in the same commit. |
| DEV-7 | WHEN the build stages the extension, IT MUST copy `README.md` without the one block between `<!-- repository-only:start -->` and `<!-- repository-only:end -->`, whole where it has no marker, MUST fail where the markers are not one start and one end in that order, AND MUST stage the license and the third-party notices. |
| DEV-8 | WHEN the shipped extension is built, THE build MUST define `FACADE_TEST_MODE` as false, AND its manifest and bundles MUST hold no test command, test probe or fake CLI; THE integration build MUST be staged apart, in `build/extension-it/`. |

### Packaging and release

Choose the source of `FACADE_FRAMEWORK_PROGRAMS` for DEV-10.

| Value | Programs |
| --- | --- |
| unset or `release` | The signed programs of the GitHub release `framework/<facadeFrameworkVersion>`, downloaded over HTTPS without credentials, refused where the archive differs from the release's `SHA256SUMS` or, where the host checks signatures (Windows and macOS), a program's signature is not valid |
| `source` | Built from `framework/` in release mode; on Linux a static musl build that runs on every Linux |
| a folder | That folder's programs as they are, such as an installed Facade Framework's build folder, which packaging only reads |

| ID | Rule |
| --- | --- |
| DEV-9 | WHEN the extension is packaged, THE packaging MUST refuse a Window Component whose version differs from the workspace extension's, a `facadeFrameworkVersion` other than `framework/Cargo.toml`'s workspace version, Facade Framework programs of another version, AND a `src/base/frameworkProtocol.ts` that is not a copy of `framework/protocol/protocol.ts`. |
| DEV-10 | WHEN packaging stages Facade Framework, IT MUST take the programs from where `FACADE_FRAMEWORK_PROGRAMS` says, the declared release by default, MUST refuse a release archive that differs from its `SHA256SUMS` or a program whose signature the host finds invalid, AND MUST refuse a package whose program reports another build than the one recorded. |
| DEV-11 | THE workspace extension MUST name the Window Component in its `extensionPack` AND the Window Component the workspace extension in its own, neither with `extensionDependencies`; IF they differ, THEN the build MUST fail. |
| DEV-12 | WHEN a package is made, IT MUST be for the build host's own target, MUST name it in its manifest, MUST carry only binaries of that target by their headers, AND MUST carry `facade` and `facade-mcp` (executable, static on Linux), with `conpty/conpty.dll` and `conpty/OpenConsole.exe` on Windows; THE Window Component's package MUST name no target and carry no binary. |
| DEV-13 | WHEN a release packages Windows programs, IT MUST sign each one without a trusted signature with the publisher's Artifact Signing certificate, timestamped, AND MUST package none still unsigned; WHEN it packages macOS programs, IT MUST sign them with Developer ID of team `ZTFPV7DVHN` with the Hardened Runtime AND notarize them. |
| DEV-14 | WHEN CI packages the extension for testing, IT MUST build `framework/` from source; WITH the default source choice, signed Extension packages MUST retain the declared-release selection and product-tag callers MUST retain their existing behavior. WHEN dispatch or a reusable call requests explicit source verification, THE workflow MUST accept only a nonempty release or integration branch context and an empty, identical full branch or identical forty-digit hexadecimal run SHA checkout ref, MUST refuse other choices and refs before building or signing, MUST check out the fixed run SHA and verify HEAD before building or signing and before recording package evidence, AND MUST bind the actual revision, tree, target and attempt to the package and program hashes and existing signature receipts without publishing. |
| DEV-15 | WHEN a product tag is released, THE workflow MUST use the client layout in that tag and MUST prepare a Pre-release without notes from the verified files of the six native runners, MUST mirror the same files, AND MUST publish only after the owner wrote the notes and approved; WHEN it publishes an Extension tag, IT MUST give the stores the Window Component first, MUST refuse a store file with other bytes, MUST wait until both stores serve every file byte for byte, AND MUST then make the Release stable without making it GitHub's Latest. |
| DEV-16 | WHEN CI packages a target, IT MUST pack the standalone Facade Framework archive `facade-framework-<target>.tar.gz`, or `.zip` on Windows, from the package's programs or a Framework tag's own, AND MUST install it in a temporary home to check its build; WHEN a tag is prepared, ITS Release MUST hold exactly the files of its row in Release files. |
| DEV-17 | THE catalog `extension/vscode/archive/catalog.json` MUST list each version first published to the stores with its original files and hashes, three platforms before 0.1.1 and six from 0.1.1, each with the Window Component; `release.mjs github --backfill` MUST release each from those files. |

### Localization

| ID | Rule |
| --- | --- |
| DEV-18 | WHEN a change adds or changes a text a person reads, THE same change MUST translate it into the eleven languages, the manifest's through `%key%` and `package.nls.<language>.json`, the code's through `vscode.l10n.t` and `bundle.l10n.<language>.json`, and the settings schema’s help through `settings.<language>.json` (CMD-14). |
| DEV-19 | THE command `l10n.mjs export` MUST write exactly the texts the code passes to `vscode.l10n.t`, AND `l10n.mjs check` MUST fail on a missing or obsolete text, other placeholders, other `package.nls` keys or code spans, missing or obsolete settings help or altered code spans there, an unmatched `%key%`, an English bundle unlike export's, a computed text, or a placeholder inside other braces. |
| DEV-20 | THE translations MUST keep Facade Framework, Facade Extension, CLI, YOLO and the CLIs' names untranslated, MUST write Agent capitalized in Chinese, AND MUST use one word each for worktree and location, one wording for Resume's and Pin's sessions, and one title per command. A translated dialog MUST use the same wording for an action as the button it refers to. |

### Required checks

| ID | Rule |
| --- | --- |
| DEV-21 | WHEN a change is called done, ITS author MUST have run the compile, the unit tests, the translation check, the release tools' tests where they changed, the docs check, bundling, packaging, the package checks and the integration suite, AND MUST record the editor version and the results. |
| DEV-22 | WHEN a pull request changes `extension/`, `framework/`, `docs/extension/` or the extension's workflows, THE workflow `Extension checks` MUST run the checks of DEV-21 on the six targets' native runners. |
| DEV-23 | THE docs check MUST fail on a relative link under `docs/` that names no file, AND on a rule ID cited under `extension/vscode/src`, `extension/vscode/scripts`, `extension/vscode/media`, `extension/scripts`, `extension/media`, `extension/test` or `ci` that `docs/extension/` does not define; WHEN only docs change, THE author MUST run it alone. |

### Editor isolation

| ID | Rule |
| --- | --- |
| DEV-24 | WHEN a test starts an editor, THE runner MUST use the official VS Code that `VSCODE_EXECUTABLE` names, else macOS's standard installation, AND MUST refuse an editor whose `product.json` does not say `dataFolderName` `.vscode` and `applicationName` `code`. |
| DEV-25 | WHEN a test starts an editor, THE runner MUST give it its own user-data, extensions and shared-data folders and its own Copilot, Codex and Claude homes in the run's temporary folder, AND MUST turn VS Code's built-in AI, agent host and MCP off. |
| DEV-26 | BEFORE a runner starts an editor, IT MUST remove from its environment every variable of an editor, Git or CLI session that `sanitizedEnvironment` names. |
| DEV-27 | WHEN a run cleans up, IT MUST end only processes whose command line names a path inside its temporary folder. |
| DEV-28 | THE product code MUST NOT run the editor's command line, AND a test MUST NOT run an installed editor against the owner's profile. |

### CLI isolation

| ID | Rule |
| --- | --- |
| DEV-29 | WHEN a unit-test process starts, IT MUST set `FACADE_HOME` to a new temporary folder before the first test AND remove it at exit. |
| DEV-30 | WHEN the integration suite writes a `facade.json`, IT MUST point each CLI it tests at a fake AND turn off every other entry Facade Framework lists. |
| DEV-31 | WHEN `FACADE_IT_ONLY` is `real-lifecycle`, THE runner MUST refuse a `HOME`, `USERPROFILE`, `FACADE_*` or `VSCODE_*` override, a CLI state folder outside the temporary folder and `FACADE_IT_REAL_HOME=keep` before an editor opens, AND MUST take a credential only as `${env:NAME}` of a passed variable. |

### Promotion to stable

| ID | Rule |
| --- | --- |
| DEV-33 | WHEN a Framework tag is published, THE workflow MUST find every file of its Release on the website with the Release's bytes, MUST write its `facade-framework-version.txt` as the website's marker AND read back the marker and both installers before it makes the tag GitHub's Latest, MUST stop before GitHub changes WHERE one differs, AND MUST then remove from the website every Framework Release older than the ten newest stable ones. |

## Why it works this way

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

## Commands

Run them from `extension/vscode/`, with Node 24.

| Command | What it does |
| --- | --- |
| `npm ci` | Installs the locked dependencies (DEV-6) |
| `npm run compile` | Removes `build/out/`, then compiles the code and tests (`tsc -p ./`), the page (`tsc -p ./src/webview`) and the fake CLI (`tsc -p tsconfig.fixture.json`) |
| `npm run bundle` | Assembles `build/extension/` and `build/window/` with the three bundles (DEV-7, ISL-14); `npm run watch` rebuilds on change |
| `npm run package` | The production build, Facade Framework's programs (DEV-10), then both VSIXs into `build/vsix/`, read back and checked (DEV-12); `-- --target <target>` names the host's target, `--sign` signs Windows programs, `--sign-macos <receipt>` signs and notarizes macOS ones |
| `npm run test:package` | The package checks of `scripts/package.test.mjs`, on the VSIXs `npm run package` made |
| `node --test scripts/release.test.mjs` | The release tools' tests, with a disposable release transport |
| `node scripts/l10n.mjs check`, `export` | The translation check and the English bundle (DEV-19) |
| `node ../scripts/framework.mjs [--target <triple>]` | Stages Facade Framework's programs in `../bin/` alone |
| `node scripts/release.mjs version <product>/<version>` | Changes one product's manifests and lockfile (DEV-9) |

Use `extension/vscode/scripts/` for the editor package and `extension/scripts/` for shared native
programs. A verified package used in integration must match its evidence digest.

## Release files

For source verification (DEV-14), `framework_source=source` requires a release or integration branch.
Verify the checkout against `GITHUB_SHA` before signing and recording evidence. Vendored Windows ConPTY
binaries keep their separate provenance and verified signatures. For store publication (DEV-15),
allow up to 15 minutes for both stores to serve identical bytes. An Extension release never becomes Latest.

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

## The website mirror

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

## Release environments

| Environment | Jobs | Variables and secrets |
| --- | --- | --- |
| `extension-signing` | The Windows jobs of a run that signs, such as a release (DEV-13) | The variables `AZURE_CLIENT_ID` and `AZURE_TENANT_ID`: the identity Azure trusts to sign with Artifact Signing |
| none | A release's macOS packaging jobs (DEV-13) | The secrets `APPLE_SIGNING_CERTIFICATE_P12_BASE64`, the Developer ID Application identity with its private key, and `APPLE_SIGNING_CERTIFICATE_PASSWORD`, its password; `APPLE_NOTARY_KEY_P8_BASE64`, the App Store Connect API key, with `APPLE_NOTARY_KEY_ID` and `APPLE_NOTARY_ISSUER_ID` |
| `extension-mirror` | `Website release mirror` and `Promote the verified stable release` | The variable `CLOUDFLARE_ACCOUNT_ID` and the secret `CLOUDFLARE_API_TOKEN`, a token for the bucket's files |
| `extension-stores` | `VS Code Marketplace and Open VSX`, after the owner's approval | The secrets `VSCE_PAT` and `OVSX_PAT`, with which it publishes through `@vscode/vsce@4.1.0` and `ovsx@1.3.0` |

## Retired rule IDs

Until 0.1.6, Facade Framework's code and docs cited rule IDs of the extension's documents that 0.1.5 had. Those
documents are gone, and the citations now name the rules that cover them. The table stays as the key to older
commits, pull requests and issues: each ID below means the rule that covers it now. `CONFIGURATION-3` and
`CONFIGURATION-4` appeared only in lists, as `CONFIGURATION-2, 3` and `CONFIGURATION-1.4, 2, 3, 4`.

| Old ID | Cited in before 0.1.6 | Covered now by |
| --- | --- | --- |
| CONFIGURATION-1 | `framework/crates/base/src/settings.rs` | SET-1 to SET-5 |
| CONFIGURATION-1.3 | `framework/crates/base/src/settings.rs` (`TEMPLATE`) | SET-2 |
| CONFIGURATION-1.4 | `framework/crates/base/src/settings.rs`; `framework/tests/tests/configuration.rs`, `yolo.rs` | SET-4, SEC-1, START-14, LIFE-9 |
| CONFIGURATION-2 | `framework/crates/base/src/settings.rs`; `framework/crates/daemon/src/control/launch/mod.rs`; `framework/crates/kernel/src/interface/entries.rs`; `framework/tests/tests/configuration.rs` | SET-6 to SET-9 |
| CONFIGURATION-3 | `framework/crates/daemon/src/control/launch/mod.rs`; `framework/tests/tests/configuration.rs` | SET-10 to SET-12, SET-16 |
| CONFIGURATION-4 | `framework/tests/tests/configuration.rs` | SET-5, SET-9, SEC-45 |
| CONFIGURATION-2.1 | `framework/crates/base/src/model/agent.rs`, `settings.rs`; `framework/crates/kernel/src/interface/entries.rs`; `framework/protocol/protocol.schema.json`, `protocol.ts`; `framework/tests/tests/configuration.rs`; `docs/framework/spec/interfaces/daemon-api-types.md` | SET-6, SET-8, SET-17 |
| CONFIGURATION-2.2 | `framework/crates/base/src/platform/programs/mod.rs`, `programs/windows.rs`; `framework/crates/daemon/src/control/launch/mod.rs`; `framework/crates/kernel/src/interface/entries.rs`; `framework/tests/tests/configuration.rs` | SET-7, SET-9, SET-13, SET-14 |
| CONFIGURATION-2.3 | `framework/crates/kernel/src/interface/entries.rs` | SET-6, START-24 |
| CONFIGURATION-2.4 | `framework/crates/kernel/src/interface/entries.rs` | SET-7, SEC-45; how an icon shows: VIEW-15 |
| CONFIGURATION-3.1 | `framework/crates/kernel/src/interface/arguments.rs` | SET-11 |
| CONFIGURATION-3.2 | `framework/crates/kernel/src/interface/entries.rs`; `framework/tests/tests/configuration.rs` | SET-10 |
| CONFIGURATION-3.3 | `framework/crates/kernel/src/interface/arguments.rs`, `entries.rs`; `framework/tests/tests/configuration.rs` | SET-12 |
| CONFIGURATION-3.4 | `framework/crates/daemon/src/control/launch/mod.rs`, `control/start.rs`; `framework/tests/tests/configuration.rs` | SET-16, LIFE-25 |
| CONFIGURATION-4.1 | `framework/crates/base/src/settings.rs`; `framework/crates/daemon/src/control/launch/mod.rs`; `framework/crates/kernel/src/interface/arguments.rs`, `entries.rs`; `framework/tests/tests/configuration.rs`, `yolo.rs` | SET-5, SET-9, SET-13, SET-17, SEC-45 |
| CLIS-1.2 | `framework/crates/base/src/platform/programs/windows.rs` | START-22, SET-13 |
| CLIS-1.3 | `framework/tests/tests/yolo.rs` | SEC-2, START-11 |
| CLIS-1.4 | `framework/crates/base/src/model/agent.rs`; `framework/crates/kernel/src/interface/arguments.rs`, `entries.rs`, `mod.rs`; `framework/protocol/protocol.schema.json`; `framework/tests/tests/configuration.rs`; `docs/framework/spec/interfaces/daemon-api-types.md` | SET-12; Muse Code's effort START-30 |
| CLIS-2.1 | `framework/crates/kernel/src/runtime/agent/typist/mod.rs`; `framework/crates/drivers/src/lib.rs` | MSG-34; Windows console typing MSG-33 |
| CLIS-2.3 | `framework/crates/base/src/model/terminal.rs` (`display_line`) | None: no Framework rule covers the one-line display of untrusted text |
| CLIS-3.1 | `framework/crates/kernel/src/interface/arguments.rs`; `framework/crates/drivers/tests/launch.rs`, `lib.rs`; `framework/tests/tests/configuration.rs` | SET-11; Antigravity's `-settings` START-28 |
| CLIS-3.3 | `framework/crates/kernel/src/runtime/agent/actor/start.rs`; `framework/tests/tests/yolo.rs` | START-12, START-13, SEC-4 |
| CLIS-3.4 | `framework/crates/drivers/tests/launch.rs`; `framework/tests/tests/configuration.rs` | START-28 |
| CLIS-4.2 | `framework/crates/daemon/src/control/start.rs`; `framework/tests/tests/configuration.rs` | DAPI-20, LIFE-34, LIFE-35 |
| MCP-1.1 | `framework/tests/tests/reliability.rs`; `docs/framework/spec/interfaces/mcp.md` | MCP-7, MSG-4, DAPI-28 |
| MCP-1.2 | `framework/crates/daemon/src/access/mcp/lines.rs`; `framework/tests/tests/reliability.rs`; `docs/framework/spec/interfaces/mcp.md` | MCP-6 |
| MCP-1.3 | `framework/tests/tests/reliability.rs`; `docs/framework/spec/interfaces/mcp.md` | MCP-11, MCP-15 |
| MCP-3.1 | `framework/tests/tests/yolo.rs` | MCP-16, SEC-8 |
| RULES-1.2 | `framework/crates/daemon/src/bus/messages/outcome.rs`, `bus/messages/mod.rs`; `framework/tests/tests/reliability.rs` | MSG-1, MSG-18 to MSG-21, MSG-23, MCP-11 |
| RULES-2.2 | `framework/tests/tests/yolo.rs` | LIFE-1, LIFE-2, LIFE-29 |
| RULES-2.3 | `framework/crates/daemon/src/network/lookup.rs` | LIFE-3 to LIFE-8, DAPI-10, DAPI-11 |
| RULES-4.2 | `framework/crates/daemon/src/control/start.rs`; `framework/tests/tests/yolo.rs` | LIFE-24, LIFE-25, SET-16 |
| RULES-4.3 | `framework/crates/base/src/settings.rs`; `framework/crates/daemon/src/network/lookup.rs`; `framework/tests/tests/yolo.rs`; `docs/framework/spec/interfaces/settings.md` | SEC-1, SEC-8, MCP-16 |
| RULES-5.2 | `framework/tests/tests/reliability.rs` | MSG-21, LIFE-35 |
| RULES-5.3 | `framework/crates/daemon/src/bus/messages/mod.rs` | MSG-9, STORE-12 |
| COLLABORATION-2.2 | `framework/crates/kernel/src/runtime/agent/actor/start.rs`; `framework/crates/drivers/src/lib.rs` | START-42, START-47 |
| COLLABORATION-4.2 | The daemon's MCP result files, removed in Facade Framework 0.1.2 | LIFE-46 |
| LIFECYCLE-2.1 | `framework/crates/base/src/settings.rs`; `framework/crates/daemon/src/control/launch/mod.rs`, `control/start.rs`; `framework/tests/tests/configuration.rs` | LIFE-9, LIFE-19 |
| WORKTREES-2.2 | `framework/crates/daemon/src/control/locations/worktrees.rs` | LIFE-34 |
| WORKTREES-4.2 | `framework/crates/daemon/src/control/locations/worktrees.rs` | LIFE-34; the Git environment and its timeouts: none |

VIEW-24, a card's own word for a turn that ended out of sight, went in 0.1.8 (FE-7). Such a
card says what an idle agent's says (VIEW-22).

## Change guide

- For a change to behavior, update the owning rule first. Change a reference only if it would now
  mislead its reader. Keep decisions in the [change register](changes/README.md) and evidence in the PR.
  A test or private rename by itself needs no handwritten page change.
- **A new text a person reads.** Say it through `vscode.l10n.t` or a manifest `%key%`, run `node scripts/l10n.mjs
  export`, translate it into the eleven languages, and run the check (DEV-18, DEV-19).
- **A new dependency.** `npm install` it, review the lockfile in the same commit, and check that the bundle still loads
  alone and the package still holds no unbundled module (DEV-6, ISL-14).
- **A new workbench command or editor API.** Only a public API or a command a person can bind; a newer API than 1.105
  raises the minimum in both manifests and the `@types/vscode` pin together (DEV-1, DEV-3).
  VS Code 1.105.1 shipped without `Repository.createWorktree` in its built-in Git extension.
  Keep worktree creation in the Framework start request (EXT-17).
- **A new target, program or release file.** Change `../scripts/native.mjs`, `../scripts/framework.mjs`, the package checks, the CI
  matrix and the release tools together, and [Release files](#release-files). A new ConPTY in `framework/vendor/conpty/`
  changes the third-party notices and their package check with it.
- **A change to the website mirror.** Deploy `.github/release-mirror/` before a release relies on it.
- **A new script or check.** Cite its rule in the code.
- **A changed test runner or fixture.** Keep DEV-24 to DEV-31: a new editor gets its profile from `editorProfile`, a new
  CLI entry a fake.

## Pitfalls

- **An unsigned Windows program.** Microsoft Defender quarantined an unsigned `facade.exe` as
  `Trojan:Win32/Bearfoos.A!ml`, which ended the running Facade Framework and every agent with it, and Smart App Control
  refuses an unsigned program; releases sign every program (DEV-13).
- **VS Code's agent host in a test editor.** Without its own homes and its AI turned off, a test editor's agent host
  reads the person's Copilot, Codex and Claude homes and runs the MCP servers configured there (DEV-25).
- **The Facade Code IDE as a test editor.** It loads its own agent extension and can share the person's data folder;
  the runners refuse it (DEV-24).
- **A built-in nobody turned off.** An integration run whose `facade.json` turned off only the six built-ins the tests
  know started the person's installed Devin, which Facade Framework knows too (DEV-30).
