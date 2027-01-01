# Facade Extension documentation

Use this index to find the relevant rule or see which part of the product handles the task.
For installation, use the [Extension guide](../../extension/README.md).
For build commands and test isolation, follow [extension/AGENTS.md](../../extension/AGENTS.md).

## Documents

| Task | Rules | Implementation and checks |
| --- | --- | --- |
| Align the two clients | [Design](spec/design.md) | [Architecture](architecture.md) and [engineering](engineering.md) |
| Change the VS Code client | [VS Code](spec/vscode/rules.md), [commands](spec/vscode/commands.md), [panel](spec/vscode/panel.md), [pickers](spec/vscode/pickers.md) | [VS Code responsibilities](islands/vscode.md) |
| Connect a VS Code window | [Window](spec/vscode/window.md), [terminals](spec/vscode/terminals.md), [workspace agents](spec/vscode/workspace-agents.md) | [Window Component](islands/vscode.md#window-component) |
| Change the JetBrains plugin | [Plugin rules](spec/jetbrains/rules.md) | [JetBrains responsibilities](islands/jetbrains.md) |
| Configure a different API provider for a CLI | [Provider setup](spec/overview.md#set-up-another-api) | [Framework settings](../framework/spec/interfaces/settings.md) |
| Verify a change | [Testing](quality/testing.md) | [Acceptance](quality/acceptance.md) and [performance](quality/performance.md) |
| Trace a decision | [Changes](changes/README.md) | [Glossary](glossary.md) and [Framework](../framework/README.md) |

## Rule IDs

Use each ID, such as `VIEW-12`, for just one rule. Cite it in code comments, tests and commits.
Check shared and VS Code citations with the repository checks and JetBrains citations with the
plugin tests. Never reuse a released ID. See the [retired ID index](engineering.md#retired-rule-ids).

Some checks are manual. A search for a rule ID can miss an existing test, so also search
by behavior.

| Prefix | Document |
| --- | --- |
| JB | `spec/jetbrains/rules.md` |
| EXT | `spec/vscode/rules.md` |
| VIEW | `spec/vscode/panel.md` |
| PICK | `spec/vscode/pickers.md` |
| AGENT | `spec/vscode/workspace-agents.md` |
| TAB | `spec/vscode/terminals.md` |
| WIN | `spec/vscode/window.md` |
| CMD | `spec/vscode/commands.md` |
| DATA | [Storage](spec/interfaces/storage.md) |
| CALL | [Facade Framework interface](spec/interfaces/framework.md) |
| ISL | `architecture.md` |
| DEV | `engineering.md` |

## Writing these documents

Use the [shared writing rules](../framework/README.md#writing-these-documents).
Omit links by default. Link only to the next page the reader needs. State the relevant facts here.
Do not link to past commits or specific lines of code.

Record differences between editors in `spec/design.md` and client rules in `spec/vscode/` or
`spec/jetbrains/`. The JetBrains table points to source and check files. Keep manual steps where
automation cannot check the interaction.
