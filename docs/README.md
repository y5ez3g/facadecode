# Facade Code documentation

Facade Code is the brand of three products. **Facade Framework** runs coding CLIs such as Claude Code and Codex as
agents across your machines: it keeps each CLI in a terminal, delivers messages between agents and gives every CLI
its tools over MCP. **Facade Extension** brings those agents into VS Code: a panel of agents and their terminals.
**Facade Code IDE** is the editor product, specified in [ide/](ide/). [Product](product.md) describes what the
Framework and the Extension do for a person.

## How the products connect

```mermaid
flowchart LR
    P["person"] -->|Shell: facade| F["Facade Framework<br/>one per Facade home"]
    V["VS Code + Facade Extension"] -->|daemon protocol| F
    A["agents and external apps"] -->|MCP: facade-mcp| F
    F -->|starts, reads, types| C["coding CLIs"]
    F <-->|SSH| R["Facade Framework<br/>on other machines"]
```

Facade Framework is the base: one keeper and one daemon per Facade home hold the agents, and every entry point
connects to the Framework of its own home. Facade Extension is a client of the Framework; it owns the editor's
panel, workspace membership and Pins, never the agents themselves. Who owns what in detail, from the
models to SSH access, is in the [Framework overview](framework/spec/overview.md).

## Where to start

| You want to | Read |
| --- | --- |
| Know what the products do | [Product](product.md) |
| Use or change Facade Framework | [Framework docs](framework/README.md): reading order, spec, islands and quality |
| Use or change Facade Extension | [Extension docs](extension/README.md) |
| Work on the IDE | [IDE docs](ide/) and [IDE engineering](ide/engineering.md) |
| Run CI or a release | [CI](process/ci.md), [CI acceptance](process/ci-acceptance.md), [Release](process/release.md) |
| Read the translated README, contribution guide and security policy | [Locales](locales/README.md) |

IDE source and development commands live in `../ide/`; extension source belongs in `../extension/`; Framework
source is in `../framework/`.

## How these docs are organized

- **By product, then by purpose.** Each product has `spec/` (what it does, including its interfaces), `islands/` (how
  it is built) and `quality/` (how it is proven: tests, performance and acceptance). Facade Framework is organized
  this way now; Facade Extension and the IDE follow as their own changes land.
- **One fact in one place.** Other documents link to it or cite its rule ID instead of repeating it.
- **Two halves.** Each document has a Guide for people, then a Reference for AI agents: rules in EARS with their code
  and tests, invariants, a change guide, pitfalls and open questions.
- **Rule IDs.** Rules carry IDs such as `NET-12`. An ID is never reused once released. Code comments, test names and
  commit messages cite them, so a rule leads to its code and the code leads back to its rule.
- **Machine-readable files stay with the code.** Schemas, generated types and the changelog live beside the code that
  produces them; the docs link to them.
- **Shared folders.** `assets/` holds images, `locales/` the translated public pages, and `process/` the processes
  that span products.
