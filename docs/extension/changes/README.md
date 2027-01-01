# Facade Extension change register

[0.1.8](0.1.8.md) covers VS Code and JetBrains.

## Recording a change

1. Give each release item the next unused `FE-<number>` across versions. Keep the ID when the item moves.
   Group related commits. A private rename or an extra test needs no new entry on its own.
2. Add one row with the ID, the change for each affected client and the status. Distinguish implementation
   from verification. For work in progress, keep a short note on the problem, limits and dated approvals
   in the approver's words. Cite the relevant rule or Framework ID.
3. Keep checks, results and gaps in the PR. Once the work is complete and merged, keep only the row.

The version here is a target. The [manifests](../engineering.md#packaging-and-release) determine what
the build produces. Keep the behavior rules current and use the
[release notes guide](../../process/release.md) for changes people will see in the store.
