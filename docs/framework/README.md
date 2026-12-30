# How Facade Framework is built

Facade Framework runs coding CLIs as agents. Each managed agent has its own terminal.
You can start Codex in Shell and open its terminal in a VS Code tab.

Close the tab and Codex keeps running. It can still receive messages.
The **keeper** holds the terminal open. The **daemon** saves incoming messages
and uses the **kernel** to submit them in that terminal.

## The eight islands

An **island** is a part of the code that owns its data and exposes a small interface.
Each of the eight top-level islands is a Rust crate.

Solid arrows show requests. Dotted arrows point to the protocols the daemon and keeper share.

```mermaid
flowchart TB
    facade["facade"] -->|Shell commands| daemon
    relay["relay"] -->|MCP requests| daemon
    daemon -->|Run an agent| kernel
    kernel -->|Read the screen| screen
    kernel -->|Get CLI rules| drivers
    kernel -->|Start the CLI| keeper
    daemon -.-> base
    keeper -.-> base
```

### Where requests come from

- **[facade](islands/facade.md)** handles Shell commands and the hooks a CLI calls to report events.
- **[relay](islands/relay.md)** runs as `facade-mcp`. It passes MCP requests and responses
  between an agent or app and the daemon.

### What keeps agents running

- **[daemon](islands/daemon.md)** keeps agent records and inboxes. It checks who can reach
  each agent and forwards requests to other machines over SSH.
- **[keeper](islands/keeper.md)** starts the CLI processes and holds their terminals.
  This lets the CLIs keep running while a new daemon takes over.

### How the kernel works with different CLIs

- **[kernel](islands/kernel.md)** prepares each run, reads the agent's state and types into
  its terminal. It checks whether the CLI accepted each message.
- **[drivers](islands/drivers.md)** contains one folder per built-in CLI. Each folder holds a
  JSON rule file and the Rust code for behavior the file cannot describe. The pages in
  [`drivers/`](drivers/README.md) say what each CLI's driver does.

The kernel defines the interface each driver implements. The `facade` program registers the
drivers at startup. That lets the kernel ask a driver how to recognize a dialog without
having to name any particular CLI.

### What the other islands share

- **[screen](islands/screen.md)** turns terminal output into rows of cells and tracks the cursor.
  When you attach, it can redraw the screen even if you missed all the earlier output.
- **[base](islands/base.md)** defines the protocols and shared data types.
  It also provides settings, paths and access to operating system services.

## How a message reaches an agent

Suppose you [started Codex as Ada](../product.md#shell) and left it running in the background.
From Shell, ask Ada a question and wait for delivery.

```sh
facade send -w Ada "How do I run the tests in this project?"
```

1. **Find Ada.** The `facade` program sends an `agent.send` request to the local daemon.
   If Ada runs on another machine, the local daemon forwards the request to that machine.
2. **Save the message.** Ada's daemon assigns a message number and saves the message in
   Ada's inbox. Without `-w`, Shell can report `Saved` and return at this point.
3. **Check the terminal.** The `screen` crate turns Codex's output into a screen the kernel
   can read. The kernel uses the Codex driver's rules to recognize prompts.
   If Codex is asking for permission, delivery pauses so the message cannot answer for you.
4. **Submit the message.** The kernel types the 📨 symbol first. If it appears alone in
   the input box, the kernel pastes the rest. It waits for the box to update and settle
   before sending Enter.
5. **Confirm delivery.** The kernel looks for evidence that Codex accepted the message,
   such as the text leaving the input box. The daemon records the outcome.
   On success, Shell prints `Delivered`. Ada may still be working on the answer.

For example, if Ada's daemon assigned the number `m17`, Codex receives this text.

```text
📨 Message m17 from command line
How do I run the tests in this project?
```

When another agent calls `send_message`, the relay carries the request to the daemon.
The tool returns once the daemon saves the message. If delivery later fails,
the sender gets a notice.

## How agents survive an upgrade

The keeper and daemon run as separate processes of the same program, `facade`.
Each Facade home runs at most one of each. If neither is running, `facade start`
starts the keeper, which starts the daemon.

During a compatible upgrade, the keeper starts the new daemon while the CLIs continue to run.
The new daemon reconnects to their terminals and rebuilds each screen from its log.
It also checks which messages were still in progress.
Open terminals in Shell and VS Code reconnect automatically. The CLI session continues.

## Where to go next

- [Build Facade Framework](../../framework/README.md#build-and-test) and
  [try it in a temporary Facade home](../../framework/README.md#try-it-in-a-temporary-facade-home).
- [Add support for a CLI](../../CONTRIBUTING.md#adding-a-cli).
- Look up a term in the [glossary](glossary.md) or find a crate in the [source tree](../../framework/crates/).

## Documents

### Behavior and interfaces

| Task | Documents |
| --- | --- |
| Decide which product handles a task | [Overview](spec/overview.md#who-owns-what) |
| Start or resume an agent | [Startup](spec/startup.md), [settings](spec/interfaces/settings.md) and [CLI rule format](spec/interfaces/cli-rule-format.md) |
| Send a message or follow a reply | [Messaging](spec/messaging.md) |
| Attach, type or scroll | [Terminals](spec/terminals.md) |
| Connect machines or upgrade an installation | [Network](spec/network.md) |
| Recover agents and their data | [Lifecycle](spec/lifecycle.md) and [storage](spec/interfaces/storage.md) |
| Check permissions and credentials | [Security](spec/security.md) |
| Use a command or call a tool | [Shell](spec/interfaces/shell.md) and [MCP](spec/interfaces/mcp.md) |
| Connect a client to the daemon | [Daemon API](spec/interfaces/daemon-api.md) and [data types](spec/interfaces/daemon-api-types.md) |
| Work with the keeper | [Keeper API](spec/interfaces/keeper-api.md) |

The [protocol files](../../framework/protocol/) contain the JSON schemas and TypeScript definitions.

### Implementation and checks

| Topic | Documents |
| --- | --- |
| Island boundaries | [Architecture](islands/architecture.md), [crate index](islands/architecture.md#crate-index) and [island definitions](../../framework/islands.json) |
| Entry points | [facade](islands/facade.md) and [relay](islands/relay.md) |
| Services | [daemon](islands/daemon.md) and [keeper](islands/keeper.md) |
| Running a CLI | [kernel](islands/kernel.md), [agents](islands/kernel-agent.md), [runs](islands/kernel-runs.md) and [drivers](drivers/README.md) |
| Shared code | [base](islands/base.md) and [screen](islands/screen.md) |
| Changes and compatibility | [Engineering](islands/engineering.md) |
| Verification | [Testing](quality/testing.md), [acceptance](quality/acceptance.md) and [performance](quality/performance.md) |
| Releases | [Process and handbooks](release/README.md) and [change register](changes/README.md) |

## Rule IDs

A rule ID such as `NET-12` links a rule to the code, tests and commits that cite it.
Use its prefix to find the document that defines it. Never reuse a released ID. A rule that covers only one CLI
stands on that CLI's page in [`drivers/`](drivers/README.md).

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

[Who reads what](../README.md#who-reads-what) says which pages are for people and which are for agents. The pages for
agents share one form.

State each fact once. Use the sections below in this order, and leave out those that a page does not need.

| Section | What it holds |
| --- | --- |
| Opening | State what the page covers, then say when to read it. Begin the second paragraph with “Read this page before you …”. |
| Rules | One table with the columns ID, Rule, Implementation, Test and Status. A rule is one row in EARS form, with MUST, MUST NOT or MAY. Implementation and Test name a file and a symbol, never a line number. Use `none` in the Test column if no test checks the rule. |
| Details | List additional facts by rule ID, such as limits and exceptions. Give the reason for a decision in one sentence. |
| Examples | For each rule that needs judgment, give one row with the columns Passes, Fails and Ask the owner. Name a file and a function in each example. |
| Tables and formats | What the rules refer to: states, fields, file formats and generated parts. |
| Not done | Deliberate omissions and known limitations. |
| Invariants | Conditions that must remain true and that no rule states. |
| Change guide | What has to change together, and which tests to run. |

A page about an island has What it owns, Boundaries, Interface and How it works in place of the rules. A page under
`quality/` says what is checked or measured, how to run it and how to add to it.

Keep the ID of a retired rule, because code and commits may still cite it. Start its list item or table row with the ID,
followed by “Retired”.
