# Facade Extension

Both editor clients follow the [editor design](../docs/extension/spec/design.md).
The [native JetBrains plugin](jetbrain/README.md) builds in [`jetbrain/`](jetbrain/) with Kotlin, JDK 21 and Gradle.
The [VS Code client](vscode/README.md) and its Window Component build together in
[`vscode/`](vscode/). See the [user guide](vscode/GUIDE.md) and [build instructions](AGENTS.md#5-build-and-test).

The extension directory holds the Node version, licenses, [translations](l10n/), [brand and CLI images](media/),
[Framework packaging tools](scripts/), [simulated CLI](test/fakeCli.ts) and [filter cases](test/filter.json). Each client owns its build output.
The packaging tools stage native programs in `bin/` and cache downloaded releases in `.framework-release/`.
