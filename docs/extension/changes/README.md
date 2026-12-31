# Facade Extension change register

Find a change by its target Extension version, then follow its ID to the reason, implementation and checks.
The register starts with the VS Code directory move. Earlier releases are in the
[VS Code changelog](../../../extension/vscode/CHANGELOG.md).

| Version | Status | Changes |
| --- | --- | --- |
| [0.1.8](0.1.8.md) | In development | [FE-1](0.1.8.md#fe-1) Move the VS Code client into its own directory · [FE-2](0.1.8.md#fe-2) Display the Kimi Code icon and avatar · [FE-3](0.1.8.md#fe-3) Test lock recovery · [FE-4](0.1.8.md#fe-4) Measure terminal input after startup · [FE-5](0.1.8.md#fe-5) Recognize Kimi Code in facade.json · [FE-6](0.1.8.md#fe-6) Show messages and notices in their own words · [FE-7](0.1.8.md#fe-7) Give each state one sentence · [FE-8](0.1.8.md#fe-8) Show Qwen Code's icon and accept its settings · [FE-9](0.1.8.md#fe-9) Focus the first terminal opened in a window · [FE-10](0.1.8.md#fe-10) Add the JetBrains client |

## Recording a change

1. Add a row and a record to the target version's file. Use the next `FE-<number>` across all versions.
   Keep the ID if the change moves to another release. Group related commits under one ID.
2. Name the client or shared component, the problem, what changes, the files and rules involved, and what a
   person will notice. Link any related [Framework record](../../framework/changes/README.md).
3. Link the pull request and implementation commits. Record checks actually run, their results and any gaps.
   Date each decision or status change in the record's history.
4. Mark the change **Implemented** when the code exists, **Verified** when its checks pass and **Released**
   when its version ships. Link the release tag when it ships.

The version here is a target. The [manifests](../islands/engineering.md#packaging-and-release) determine what
the build produces. Keep the [behavior rules](../README.md#rule-ids) current and use the
[release notes guide](../../process/release.md) for changes people will see in the store.
