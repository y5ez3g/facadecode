# Facade Extension documentation

Facade Extension connects editors to Facade Framework. It lists agents, starts and resumes them,
and opens their terminals in editor tabs. These documents say what it does
(`spec/`), how it is built (`islands/`) and how it is proven (`quality/`). Facade Framework's own documents are in
[docs/framework](../framework/README.md); where the two products share a concept, these documents link to the
Framework's rather than repeat it. How to build, test and package the extension: [extension/AGENTS.md](../../extension/AGENTS.md).

## Reading order

1. [Overview](spec/overview.md): what Facade Extension is, its principles, and who owns what between it and Facade
   Framework.
2. [Glossary](glossary.md): the editor's words, added to [Facade Framework's](../framework/glossary.md).
3. The behavior specs for the area you work on, then the interfaces it touches.
4. [Architecture](islands/architecture.md): the processes, the islands and the rules between them; then the page of
   each island you change.
5. [Engineering](islands/engineering.md): how work on the extension is done, and the checks it passes.
6. [Testing](quality/testing.md) and [acceptance](quality/acceptance.md) before you call a change done.

## Documents

The [Extension change register](changes/README.md) lists the work in each version and links to its verification.

### Spec: what it does

| Document | Covers |
| --- | --- |
| [Design](spec/design.md) | Common tasks, differences between editors and how to compare them |
| [JetBrains](spec/jetbrains.md) | The native tool window, actions, pickers, terminal and build |
| [Overview](spec/overview.md) | What Facade Extension is, its principles, who owns what, what it does not do, using another API |
| [Panel](spec/panel.md) | The agents view: its cards, their state and details, their order, the card menu, the page |
| [Pickers](spec/pickers.md) | Filter Agents, New Agent, Resume Agent, Go to Agent and Manage Machines |
| [Workspace agents](spec/workspace-agents.md) | The workspace's agents: starts and resumes, Stop, Rename, an agent's end, Pin, Unpin and Pin restoration |
| [Terminals](spec/terminals.md) | Agent tabs, keys and mouse, pin marks, the pinned tabs after a reload, the terminals' environment |
| [Window](spec/window.md) | A window's life: activation, its Facade home, the connection, failures, the upgrade from 0.1.5, the Window Component |

### Interfaces: kept compatible across upgrades

| Document | Covers |
| --- | --- |
| [Commands](spec/interfaces/commands.md) | Commands, menus, context keys and the setting |
| [Storage](spec/interfaces/storage.md) | Workspace state and the files in the Facade home's `extension/` folder |
| [Facade Framework](spec/interfaces/framework.md) | The Daemon API operations and topics the extension uses, and how their failures read |

### Islands: how it is built

| Document | Covers |
| --- | --- |
| [Architecture](islands/architecture.md) | The processes, the island map of `extension/vscode/islands.json`, the rules between islands |
| [Engineering](islands/engineering.md) | Public editor APIs, build, packaging and release, localization, checks, isolation, retired rule IDs |
| [Facade Framework connection](islands/framework-connection.md) | The connection to Facade Framework and its typed calls and watches |
| [Workspace agents](islands/workspace-agents.md) | The roster and Pins, agent operations, Pin recovery |
| [Terminal view](islands/terminal-view.md) | Agent tabs and the terminal's data and input |
| [Launch and locations](islands/launch-and-locations.md) | The location catalog, location rows and the New Agent flow |
| [Panel and pickers](islands/panel-and-pickers.md) | The card model and filter, the webview, the agent pickers |
| [Window Component](islands/window-component.md) | Window identity and stale tab cleanup |
| [Migration](islands/migration.md) | The upgrade from 0.1.5 |
| [JetBrains plugin](islands/jetbrains.md) | The packages of the JetBrains plugin, what each one owns and how they work together |

### Quality: how it is proven

| Document | Covers |
| --- | --- |
| [Testing](quality/testing.md) | Test layers, commands, where tests live and how to add one |
| [Acceptance](quality/acceptance.md) | Real-editor journeys, the acceptance cases, platforms, the previous build, failure surfaces |
| [Performance](quality/performance.md) | How panel performance changes with agent count in VS Code and JetBrains IDEs |

## Rule IDs

Every rule has an ID: a prefix and a number, such as `VIEW-12`. An ID is never reused once released. Code comments,
test names and commit messages cite it. `ci/check_docs.py` checks rule IDs in VS Code and shared extension code and
tests. `RulesTest.kt` checks citations in the JetBrains plugin and its tests. Both look up rules in the documentation of
the product that owns them. The extension's earlier documents numbered their rules by section, such as `PANEL-2.3`;
those IDs are retired, and [engineering](islands/engineering.md) lists the ones Facade Framework's code still cites,
with the rules that replace them.

| Prefix | Document |
| --- | --- |
| JB | [JetBrains](spec/jetbrains.md) |
| EXT | [Overview](spec/overview.md) |
| VIEW | [Panel](spec/panel.md) |
| PICK | [Pickers](spec/pickers.md) |
| AGENT | [Workspace agents](spec/workspace-agents.md) |
| TAB | [Terminals](spec/terminals.md) |
| WIN | [Window](spec/window.md) |
| CMD | [Commands](spec/interfaces/commands.md) |
| DATA | [Storage](spec/interfaces/storage.md) |
| CALL | [Facade Framework interface](spec/interfaces/framework.md) |
| ISL | [Architecture](islands/architecture.md) |
| DEV | [Engineering](islands/engineering.md) |

## Writing these documents

Each rule document has two halves under fixed headings, as Facade Framework's do:

- **Guide**, for people: a summary, a diagram where it helps, the rules in plain words with their IDs, tables,
  scenarios, the reasons that are not obvious, and what is deliberately not done.
- **Reference**, for AI agents: each rule in EARS form (Mavin and others, IEEE RE 2009: WHEN for an event, WHILE for a
  state, IF ... THEN for an unwanted case, WHERE for a feature), with the RFC 2119 keywords in capitals as RFC 8174
  reads them; THE extension is Facade Extension. Each rule names its implementation as a file and symbol, never a
  line number, its test as a file and title, and its status: `implemented` where the code does all the rule says,
  else `planned`, the implementation saying what the code does today. Then invariants, a change guide, pitfalls, and
  the inconsistencies and open questions, where a document names any difference between itself, the code and an
  earlier decision.

Island pages put what the island owns, its boundaries and who it talks to in the Guide, and its interface, invariants,
change guide and pitfalls in the Reference. Quality pages put strategy and standards in the Guide, and commands, where
tests live and how to add one in the Reference. A document stays under 800 lines; a longer one is split by topic.
