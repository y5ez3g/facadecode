# How Facade Framework is built

Use this index to find the relevant rule or see which part of the product handles the task.

[Tasks](#documents) · [Rule IDs](#rule-ids) · [Framework responsibilities](#framework-responsibilities)

For installation and everyday use, see the [Framework guide](../../framework/README.md).

## The eight islands

The eight islands are `facade`, `relay`, `daemon`, `keeper`, `kernel`, `drivers`, `base` and `screen`.
The [island map](architecture.md#islands) shows the dependencies each one may use.

The kernel defines the driver interface so it can ask about a dialog without knowing which CLI
drew it. A CLI-specific answer belongs in its driver (ARCH-6).

## How a message reaches an agent

1. **Saved.** The recipient's daemon assigns the message number and saves the message. An
   MCP `send_message` can return at this point. A later failure can still produce a notice.
2. **Written.** The kernel reads the CLI screen and checks the
   input box before pasting the body. A write alone cannot establish delivery.
3. **Confirmed.** If `facade send -w` cannot confirm delivery, the message may already have
   reached the CLI. Check the terminal before retrying (SHELL-17, MSG-23, MSG-35, MSG-36).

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
- [Add support for a CLI](drivers/README.md).
- Look up a term in the [glossary](glossary.md) or find a crate in the source tree (`framework/crates/`).

## Documents

### Behavior and interfaces

| Task | Documents |
| --- | --- |
| Decide which product handles a task | [Overview](#who-owns-what) |
| Start or resume an agent | [Startup](spec/lifecycle.md#start-a-cli-and-release-its-first-prompt), [settings](spec/interfaces/settings.md) and [CLI rule format](spec/interfaces/cli-rule-format.md) |
| Send a message or follow a reply | [Messaging](spec/messaging.md) |
| Attach, type or scroll | [Terminals](spec/terminals.md) |
| Connect machines or upgrade an installation | [Network](spec/network.md) |
| Recover agents and their data | [Lifecycle](spec/lifecycle.md) and [storage](spec/interfaces/storage.md) |
| Check permissions and credentials | [Security](spec/security.md) |
| Use a command or call a tool | [Shell](spec/interfaces/shell.md) and [MCP](spec/interfaces/mcp.md) |
| Write a client | [Use the daemon API](daemon-api-guide.md) |
| Connect a client to the daemon | [Daemon API](spec/interfaces/daemon-api.md) and [data types](spec/interfaces/daemon-api-types.md) |
| Work with the keeper | [Keeper API](spec/interfaces/keeper-api.md) |

The protocol files (`framework/protocol/`) contain the JSON schemas and TypeScript definitions.

### Implementation and checks

| Topic | Documents |
| --- | --- |
| Island boundaries | [Architecture](architecture.md), [crate index](architecture.md#crate-index) and island definitions (`framework/islands.json`) |
| Entry points | [facade](islands/facade.md) and [relay](islands/relay.md) |
| Services | [daemon](islands/daemon.md) and [keeper](islands/keeper.md) |
| Running a CLI | [kernel](islands/kernel.md), [agents](islands/kernel-agent.md), [runs](islands/kernel.md#run-ownership-and-daemon-handover) and [drivers](islands/drivers.md) |
| Shared code | [base](islands/base.md) and [screen](islands/screen.md) |
| Changes and compatibility | [Engineering](engineering.md) |
| Verification | [Testing](quality/testing.md), [acceptance](quality/testing.md#live-acceptance) and [performance](quality/performance.md) |
| Releases | [Process and handbooks](release/README.md) and [change register](changes/README.md) |

## Rule IDs

A rule ID such as `NET-12` links a rule to the code, tests and commits that cite it.
Use its prefix to find the document that defines it. Never reuse a released ID. A rule that covers only one CLI
stands on that CLI's page in `drivers/`.

If a search for the ID finds nothing, search test names for its lowercase form (`sec_12` for SEC-12),
then search for the behavior itself. A missing ID in the code does not mean the rule has no implementation
or tests.

| Prefix | Document |
| --- | --- |
| OVR | Overview (this page) |
| START | `spec/lifecycle.md` |
| MSG | `spec/messaging.md` |
| TERM | `spec/terminals.md` |
| NET | `spec/network.md` |
| LIFE | `spec/lifecycle.md` |
| SEC | `spec/security.md` |
| SHELL | `spec/interfaces/shell.md` |
| MCP | `spec/interfaces/mcp.md` |
| DAPI | `spec/interfaces/daemon-api.md` |
| KAPI | `spec/interfaces/keeper-api.md` |
| STORE | `spec/interfaces/storage.md` |
| SET | `spec/interfaces/settings.md` |
| ARCH | `architecture.md` |
| ENG | `engineering.md` |
| REL | [Release process](release/process.md) |

## Writing these documents

- Start with the task, the scope and the next place to look. Name sections after the decisions they support.
- Omit links by default. Link only to the next page the reader needs. State the relevant facts here.
  Do not link to past commits or specific lines of code.
- Give each rule one home. Start its table row or list item with the ID. State the trigger and required
  result in EARS form, with uppercase RFC 2119 keywords as defined in RFC 8174. Use the ID elsewhere.
  Keep retired IDs with “Retired” and a successor if there is one.
- Assume the agent has the code, tests and Git. What would it get wrong without this paragraph?
  If you cannot name a specific mistake, leave the paragraph out.
- Keep guarantees, failed approaches, known limits, approval boundaries and the reasons a simpler design
  fails. Point to the owning folder or rule for implementation details. Keep examples only where different
  readings would lead to different behavior. Flag unresolved differences for the owner.
- Update the rule when behavior changes, the island page when responsibilities or contracts change,
  and a guide when the steps change. A private rename or extra test alone changes none of them.
  Look up symbols and individual tests in source. Keep run counts and progress in the PR.

## Framework responsibilities

Framework runs agents, holds terminals, delivers messages and provides tools over MCP.

### Framework rules

| ID | Rule |
| --- | --- |
| OVR-1 | THE MCP entry point MUST let an agent read another agent's screen (`read_screen`), type text in its terminal (`type_text`) and press keys there (`press_keys`). |
| OVR-2 | WHEN background work fails after a call returned, THE daemon MUST send the calling agent one 🔔 notice that says what happened and how to continue, AND MUST NOT notify on success. |
| OVR-3 | WHEN an agent with a creator waits for the person, is in Error or ends, THE daemon MUST notify its creator once per incident, as specified in LIFE-31. |
| OVR-4 | WHERE YOLO is on, THE daemon MUST bypass the CLI's native work approvals where the CLI supports it. WHERE YOLO is on and the launch is unattended, THE daemon MUST handle supported native startup questions. |
| OVR-5 | WHEN MCP `start_agent`, Shell `start -d` or `resume -d` starts an agent, THE daemon MUST run it unattended. WHEN YOLO is off for the run, THE daemon MUST let the CLI handle updates, whoever starts it. WHEN the Shell starts an agent in the foreground or VS Code starts an agent, THE daemon MUST leave native startup questions for the person to answer and let the CLI handle updates. |
| OVR-6 | THE Shell and relay MUST select their installation's Facade home by default, and `FACADE_HOME` WHEN set. |
| OVR-7 | WHEN two builds meet, THE newer by numeric version and then commit time MUST be kept, AND a machine MUST change build only by the person's installer, `facade upgrade` or Facade Extension there, or by another machine's `machine add`, start or resume over a direct connection (NET-9, NET-45). |
| OVR-8 | THE default time limits for stopping an agent (LIFE-12), sending a message (MSG-18) and Shell `send --timeout` MUST each be 30 seconds. THE default delay before notifying a creator that an agent it started is waiting or in Error MUST also be 30 seconds (LIFE-31). |

#### Details

- (OVR-1) An agent can answer a prompt in another agent's terminal without involving a person.
- (OVR-2) An explicit wait returns the outcome of the operation.
- (OVR-3) One notice per incident keeps the creator's terminal readable while the creator waits for other agents.
- (OVR-4) Facade Framework handles the prompts it causes, whether YOLO is on or off.
- (OVR-5) For unattended launches with YOLO on, Facade Framework disables updates if the CLI lets it do so for a single run.
  Launches through MCP `start_agent` have agent origin. Shell and VS Code launches have person origin, even when an
  agent types the Shell command. The operation decides the start policy because an unattended launch cannot rely on a
  person being there to answer native startup questions.
- (OVR-6) Each Facade home has its own programs, data and services. Homes on the same computer run independently and
  connect to each other like separate computers.
- (OVR-7) If the version and commit time both match, the selected build stays in use. Installation,
  upgrades and SSH use the same order (NET-36, NET-40 to NET-42).
- (OVR-8) For MCP and plain Shell sends, MSG-18 reserves the last half second of the default time limit for the
  delivery receipt.

### Who owns what

| Responsibility | Who owns it |
| --- | --- |
| Models, reasoning, tools, sign-in and session contents | The CLI |
| Delegation, reporting, review and when to commit | Your prompts and skills |
| CLI installation, accounts and project files | You |
| An external application's processes and interface | The application |
| Commits, merges, reviews and worktree removal | Your Git tools. Facade Framework can create a worktree when starting an agent. |
| SSH configuration and account access | You. Connect the machines you control. |
| The CLI processes and their terminals | Facade Framework's keeper, one per Facade home |
| Agents, records, messages, screens, machine routes and the store | Facade Framework's daemon, one per Facade home |
| MCP lines between a CLI and the daemon | The relay, `facade-mcp` |
| Commands, output and exit codes for people and scripts | Shell, the `facade` program |
| Editor panels, workspace membership and Pins | Facade Extension |
| Local upgrades | You decide when to upgrade. Facade Framework does not initiate a local upgrade on its own. |

### Framework change guide

Get the owner's decision before changing a product principle (ENG-30). Update the owning rule
and any affected contract with the change (ENG-10).
