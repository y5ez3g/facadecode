# Facade Code documentation

Choose a task below to find the relevant rules, guides and checks.
For setup, start with [Framework](../framework/README.md) or [Extension](../extension/README.md).

Shell and the editors share a local agent list when they use the same Facade home on the
same machine. See [product boundaries](product.md) when the task spans clients.

## Who reads what

| Task | Start here | Open as needed |
| --- | --- | --- |
| Add a CLI | [Driver guide](framework/drivers/README.md) | [Driver boundary](framework/islands/drivers.md) and [tests](framework/quality/testing.md) |
| Fix a CLI | Its page in [drivers](framework/drivers/) | [Shared policy](framework/drivers/README.md#how-facade-framework-starts-a-cli) |
| Change delivery | [Messaging](framework/spec/messaging.md) | [Kernel input](framework/islands/kernel-agent.md) and [delivery tests](framework/spec/messaging.md#typing-checks) |
| Change a VS Code panel | [Panel rules](extension/spec/vscode/panel.md) | [Panel ownership](extension/islands/vscode.md#panel-and-pickers) and [tests](extension/quality/testing.md) |
| Change the JetBrains panel | [Plugin rules](extension/spec/jetbrains/rules.md) | [Plugin ownership](extension/islands/jetbrains.md) and [tests](extension/quality/testing.md#jetbrains) |
| Check a shared interaction | [Editor design](extension/spec/design.md) | [Extension index](extension/README.md) |
| Find a rule by ID | [Framework](framework/README.md#rule-ids) | [Extension](extension/README.md#rule-ids) |
| Find a decision | [Framework register](framework/changes/README.md) | [Extension register](extension/changes/README.md) |
| Release Framework | [Roles](framework/release/README.md) | [Release gates](framework/release/process.md) and [publication](process/release.md) |
| Release Extension | [Packaging and release](extension/engineering.md#packaging-and-release) | [Release files](extension/engineering.md#release-files) and [publication checks](process/release.md#before-publishing) |
| Check CI | [CI](process/ci.md) | [Acceptance inventory](process/ci-acceptance.md) |

See [translations](locales/README.md) for other languages,
[contributing](../CONTRIBUTING.md) for pull requests and [security](../SECURITY.md) to report a vulnerability.
