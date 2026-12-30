# Facade Code documentation

**Facade Framework** runs coding CLIs such as Claude Code and Codex as agents.
It keeps a terminal open for each managed agent and delivers messages between agents.

**Facade Extension** puts those agents in a VS Code panel. You can start an agent
there and open its terminal beside your files.

## How the products connect

```mermaid
flowchart LR
    S["Shell · facade"] --> F["Facade Framework"]
    V["VS Code · Facade Extension"] --> F
    M["Agents and apps<br/>facade-mcp"] --> F
    F --> T["Agent terminals"]
    F <-->|SSH| R["Facade Framework on another machine"]
```

Shell and Facade Extension share agents when they use the same Facade home on the same machine.
For example, start an agent in Shell, then use **Go to Agent...** in VS Code
to open the same terminal. [Try it with Codex](product.md#shell).

## Who reads what

| Reader | Task | Where to start |
| --- | --- | --- |
| People | Get started | [README](../README.md) and [translations](locales/README.md) |
| People | Run agents | [What the products do](product.md) and the [VS Code guide](../extension/vscode/GUIDE.md) |
| People | Explore the code | [How Facade Framework is built](framework/README.md) |
| People | Contribute or report a vulnerability | [Contributing](../CONTRIBUTING.md) and [security policy](../SECURITY.md) |
| People and AI agents | Change how a built-in CLI starts | [CLI drivers](framework/drivers/README.md) |
| People | See what changed | [Release notes](https://github.com/y5ez3g/facadecode/releases) and [Facade Extension changelog](../extension/vscode/CHANGELOG.md) |
| AI agents | Check Facade Framework behavior | [Specification](framework/spec/) and [interfaces](framework/spec/interfaces/) |
| AI agents | Change or test Facade Framework | [Islands](framework/islands/), [engineering](framework/islands/engineering.md), [quality](framework/quality/) and `docs/framework/yardstick.md` |
| AI agents | Prepare a Facade Framework release | [Release process](framework/release/process.md), [handbooks](framework/release/handbooks/) and [change register](framework/changes/README.md) |
| AI agents | Work on Facade Extension | [Extension documentation](extension/README.md) and [change register](extension/changes/README.md) |
| AI agents | Check CI or prepare release notes for either product | [Shared processes](process/) |
