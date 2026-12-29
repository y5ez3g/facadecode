# Facade Extension

The [VS Code client](vscode/README.md) and its Window Component build together in
[`vscode/`](vscode/). See the [user guide](vscode/GUIDE.md) and [build instructions](AGENTS.md#5-build-and-test).

The extension directory holds the Node version, licenses, [translations](l10n/), [brand and CLI images](media/),
[Framework packaging tools](scripts/) and [simulated CLI](test/fakeCli.ts). The client owns its build output.
The packaging tools stage native programs in `bin/` and cache downloaded releases in `.framework-release/`.
