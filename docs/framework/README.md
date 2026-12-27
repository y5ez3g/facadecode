# Facade Framework documentation

Facade Framework runs coding CLIs as agents across your machines. These documents say what it does (`spec/`), how it
is built (`islands/`) and how it is proven (`quality/`). The Rust workspace, how to build it and how to try it in a
temporary Facade home are in [framework/README.md](../../framework/README.md).

## Reading order

1. [Overview](spec/overview.md): what Facade Framework is, its principles and who owns what.
2. [Glossary](glossary.md): one word for each thing.
3. The behavior specs for the area you work on, then the interfaces it touches.
4. [Architecture](islands/architecture.md): processes, threads, the islands and the rules between them; then the page
   of each island you change.
5. [Engineering](islands/engineering.md): how the work is done, the compatibility rules and the safety rules.
6. [Testing](quality/testing.md) and [acceptance](quality/acceptance.md) before you call a change done.

## Documents

### Spec: what it does

| Document | Covers |
| --- | --- |
| [Overview](spec/overview.md) | What Facade Framework is, the product principles, who owns what |
| [Startup](spec/startup.md) | Start and resume, how each CLI is wired, YOLO |
| [Messaging](spec/messaging.md) | Messages, delivery, states, notices, Guests and identity |
| [Terminals](spec/terminals.md) | Attach, screen, typing and keys, scrolling, screen recovery |
| [Network](spec/network.md) | Machines, connections, the per-command table, install, upgrade and versions |
| [Lifecycle](spec/lifecycle.md) | An agent's life and identity; starting, stopping and recovering the local services; storage |
| [Security](spec/security.md) | YOLO, managed agents and Guests, credentials, SSH keys |

### Interfaces: kept compatible across upgrades

| Document | Covers |
| --- | --- |
| [Shell](spec/interfaces/shell.md) | Commands, arguments, exit codes, output and environment variables |
| [MCP](spec/interfaces/mcp.md) | The eight tools, their fields, roles and errors |
| [Daemon API](spec/interfaces/daemon-api.md) | The daemon's JSON-RPC, used by Shell, VS Code, the relay and other machines |
| [Keeper API](spec/interfaces/keeper-api.md) | The JSON-RPC between the daemon and the keeper |
| [Storage](spec/interfaces/storage.md) | Database tables, state files, each run's private files, logs, compatibility and retention |
| [Settings](spec/interfaces/settings.md) | `facade.json`: settings, custom programs, validation and older formats |
| [CLI rule format](spec/interfaces/cli-rule-format.md) | The fields of a built-in CLI's JSON file, generated from `framework/crates/kernel` |

The machine-readable contracts stay with the code: `framework/protocol/protocol.schema.json`,
`keeper.schema.json` and `protocol.ts`, generated from `framework/crates/base`.

### Islands: how it is built

| Document | Covers |
| --- | --- |
| [Architecture](islands/architecture.md) | Processes, threads on each platform, the island map, the rules between islands |
| [Engineering](islands/engineering.md) | Engineering and compatibility rules, large changes across islands |
| [base](islands/base.md) | Shared protocols, platform code, settings and the texts a model reads |
| [screen](islands/screen.md) | The headless terminal behind every agent |
| [kernel](islands/kernel.md), [kernel: agent](islands/kernel-agent.md), [kernel: runs](islands/kernel-runs.md) | What every CLI shares: how it is started, given tools and read; and the running agents |
| [drivers](islands/drivers.md), [terminal input](islands/terminal-input.md) | What Facade Framework knows of each CLI |
| [keeper](islands/keeper.md) | The parent of every CLI, holding its terminal |
| [relay](islands/relay.md) | `facade-mcp`, between a CLI's MCP client and the daemon |
| [daemon](islands/daemon.md), [daemon: modules](islands/daemon-modules.md) | The list of agents, the store, messages, machines and the protocol server |
| [facade](islands/facade.md) | The `facade` program: Shell commands, Attach, hooks and machine commands |

### Quality: how it is proven

| Document | Covers |
| --- | --- |
| [Testing](quality/testing.md) | Test layers, standards, commands, where tests live and how to add one |
| [Acceptance](quality/acceptance.md) | Real-device acceptance: combined rounds, the fleet, every CLI on every machine |
| [Performance](quality/performance.md) | The measured baseline: latency, resources, soak and cold connect |

### Releases: how a version is made

| Document | Covers |
| --- | --- |
| [Releases](release/README.md) | The flow from release branch to publish, the rules, the roles, what only the owner decides, and each role's handbook |
| [Change register](changes/README.md) | Every change of every version, from proposal to release: each version's scope and records |

## Rule IDs

Every rule has an ID: a prefix and a number, such as `NET-12`. An ID is never reused once released. Code comments,
test names and commit messages cite it.

| Prefix | Document |
| --- | --- |
| OVR | [Overview](spec/overview.md) |
| START | [Startup](spec/startup.md) |
| MSG | [Messaging](spec/messaging.md) |
| TERM | [Terminals](spec/terminals.md) |
| NET | [Network](spec/network.md) |
| LIFE | [Lifecycle](spec/lifecycle.md) |
| SEC | [Security](spec/security.md) |
| SHELL | [Shell interface](spec/interfaces/shell.md) |
| MCP | [MCP interface](spec/interfaces/mcp.md) |
| DAPI | [Daemon API](spec/interfaces/daemon-api.md) |
| KAPI | [Keeper API](spec/interfaces/keeper-api.md) |
| STORE | [Storage](spec/interfaces/storage.md) |
| SET | [Settings](spec/interfaces/settings.md) |
| ARCH | [Architecture](islands/architecture.md) |
| ENG | [Engineering](islands/engineering.md) |
| REL | [Release process](release/process.md) |

## Writing these documents

Each document has two halves under fixed headings, so a reader can jump to either:

- **Guide**, for people: a summary, a diagram, the rules in plain words with their IDs, tables, scenarios, the
  reasons that are not obvious, and what is deliberately not done.
- **Reference**, for AI agents: each rule in EARS form with RFC 2119 words, its implementation as a file and symbol
  (never a line number), its test and its status; then invariants, a change guide, pitfalls and open questions.

Island pages put what the island owns, its boundaries and who it talks to in the Guide, and its interfaces,
invariants, change guide and pitfalls in the Reference. Quality pages put strategy and standards in the Guide, and
commands, where tests live and how to add one in the Reference. A document stays under 800 lines; a longer one is
split by topic, as the daemon pages are.
