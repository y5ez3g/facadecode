# Facade Framework and Facade Extension

Facade Framework runs coding CLIs such as Claude Code and Codex across your machines. Agents can find one another, send
messages, read terminal output and enter text. You can start and work with them from Shell, VS Code or an application
that supports MCP.

Facade Framework provides Shell and the MCP entry point. Install its `facade` and `facade-mcp`
commands using the [standalone Shell installation](framework/spec/network.md).
[Facade Extension](../extension/vscode/GUIDE.md#install-for-your-workspace-host) connects VS Code 1.105 or later to
Facade Framework on the workspace host. To share an agent, point Shell and the editor at the same Facade home
on the execution host. Install and sign in to your coding CLI on the machine where it will run.

![Two instances of Facade Framework connect over SSH. VS Code and Shell attach to agent terminals, and an external app joins as a Guest over MCP.](assets/0-facade.svg)

## How the products connect

**Facade Framework** manages agents in one Facade home with a keeper and a daemon. A machine is one Facade
home, usually `~/.facade`. Separate `FACADE_HOME` folders on the same computer run independently and can connect
through `facade machine add` just like separate computers.

Your Facade Framework instances form a peer network using the SSH connections you configure. They can forward work through
intermediate machines. If your laptop is awake and connected to both devbox and gpu-box, devbox can reach gpu-box
through the laptop.

Use Facade Framework from Shell, the MCP entry point or VS Code.

- **Shell** runs the `facade` command for people and scripts.
- **MCP entry point** uses `facade-mcp` to connect agents and external applications.
- **VS Code** uses Facade Extension for managing agents and working in their terminals.

Each entry point connects to Facade Framework in its local Facade home. Facade Framework forwards remote requests.

```text
Facade Framework (one per Facade home)
├── keeper and daemon   Agents, runs, settings, messages and terminals
├── Shell               facade (people and scripts)
└── MCP entry point     facade-mcp (agents and external apps)

Facade Extension
└── VS Code             Manages agents and opens their terminals
```

Who owns what, from the models to SSH access, is in the [Framework overview](framework/spec/overview.md), section
"Who owns what".

## Product principles

Facade Framework's product principles are rules OVR-1 to OVR-8 in the [Framework overview](framework/spec/overview.md),
section "Rules".

## Facade Framework behavior

Each part of Facade Framework's behavior is specified once, in the Framework spec. The sections below keep the
product's outline and say where each part is specified. The [Framework docs index](framework/README.md) lists every
Framework document in reading order.

## Agents

Managed agents and Guests, numbers, names and addresses, states, and the actions on an agent (start, stop, resume,
remove, rename, list and inspect): [Lifecycle](framework/spec/lifecycle.md), the agent's life and identity, and the
[Shell interface](framework/spec/interfaces/shell.md). Permissions, YOLO, creation trees and a Guest's reach:
[Security](framework/spec/security.md). Joining as a Guest: [Messaging](framework/spec/messaging.md), Guests and
identity, and the [MCP interface](framework/spec/interfaces/mcp.md).

## Running agents

Machines, `machine add`, `connect`, `remove`, `list` and `rename`, remote installation, wake and sleep, and on-demand
connections: [Network](framework/spec/network.md). Starting an agent, with its defaults, folders and worktrees, CLIs,
environment, models and effort, folder trust and errors: [Startup](framework/spec/startup.md). Each Facade home's
`facade.json`: the [Settings interface](framework/spec/interfaces/settings.md).

### CLI differences

How Facade Framework connects to each CLI, and what a CLI or a custom program can and cannot do through it, is
specified per CLI in [Startup](framework/spec/startup.md), how each CLI is wired.

## Interaction

Use messages to communicate with agents and the terminal to see and interact with their CLIs.

### Messages

Message limits, addresses and numbers, how each kind of recipient receives a message, delivery deadlines, receipts,
notices and the watchdog: [Messaging](framework/spec/messaging.md).

### Terminals

`facade screen`, `facade type`, Attach, the shared grid, detaching, the mouse and scrolling:
[Terminals](framework/spec/terminals.md).

## Services

The keeper and the daemon, `facade status`, lifetime and logs: [Lifecycle](framework/spec/lifecycle.md), the local
services. Installation, upgrade and versions: [Network](framework/spec/network.md). How the services are built:
[Architecture](framework/islands/architecture.md).

## Shell

The `facade` commands, their arguments, output and exit codes: the [Shell interface](framework/spec/interfaces/shell.md).

## MCP

The eight tools agents and external applications use through `facade-mcp`, with their fields, roles and errors: the
[MCP interface](framework/spec/interfaces/mcp.md).

## VS Code extension

The panel lists running agents from reachable machines, including agents started from Shell and other windows.
**Auto**, the default filter in a window with a folder, shows the agents associated with the workspace; a window
without one shows **All**. The workspace remembers agents you start or resume there and shares its Pins across its
windows.

- **Panel.** A card shows the agent's name and CLI, a dot - yellow when it requires attention, red on an error - and
  what it is doing. Open details to see the title its CLI set, its reference, start time, and location. Click the card
  to open the terminal. Its tab can close while the agent runs. **Filter Agents...** shows All, Auto (this
  workspace's agents) or the locations you choose.
- **Card actions.** Use a card's Pin button to pin its agent or its menu to rename, move, or stop the agent.
  **Stop Agent** stops the agent immediately, and its card leaves the panel.
- **Find an agent.** Click a running agent's card, or use **Go to Agent...** for any running agent. **Resume Agent...**
  lists ended agents from every reachable machine and the CLIs' saved sessions in this workspace.
- **Start.** **New Agent...** starts the chosen CLI at once at the location it shows. Its Location lists the
  workspace's locations and the folders where agents run, by machine; New Location reaches any other folder and, in a
  Git repository, can make a worktree as the agent starts.
- **Reopen.** The extension restores pinned agent tabs. It can resume an ended agent with a saved session or start a
  new agent for a Pin without a session. A notification explains a failure and reports Pins removed because their
  saved sessions are gone. **Stop Agent** removes that agent's Pin from the current workspace.
- **Machines.** **Manage Machines...** lets you add machines over SSH, sign in to them, rename them, and remove saved
  connections. In a Remote - SSH window, the extension uses Facade Framework on its workspace host.
- **Terminal command.** **Install 'facade' Command in PATH** adds `facade` to your terminals when they cannot find it.
- **Window Component.** The component supplied with the extension cleans up terminal tabs left by a previous
  extension host after a reconnect or restart.
- **Extension implementation.** The extension's [overview](extension/spec/overview.md) and the pages it links describe
  Facade Framework activation and the upgrade from the legacy implementation.
- **Other actions.** Use Shell to send messages as a person. Use Git to remove a worktree.

The extension's [overview](extension/spec/overview.md) explains the editor entry in more detail. The
[Glossary](framework/glossary.md) defines shared terms such as Attach, Guest, Pin, Resume and YOLO.

## Common workflows

1. **Start in Shell and open in VS Code.** Run `facade start -d --name Ada codex` on your laptop. Copy the
   returned reference, also shown by `facade list --local`. In VS Code, use **Go to Agent...** to open Ada's terminal.
   Closing the editor leaves it running. From Shell, use `facade attach <REFERENCE>`, Ctrl+] to detach, and
   `facade stop <REFERENCE>` when you want to end the run.
2. **Run on another machine.** Save devbox with `facade machine add -p 2222 user@devbox.lan`. Then run
   `facade start --machine devbox --workdir /work/app --worktree feat-x claude`. You can attach from both
   the laptop's terminal and VS Code.
3. **Have agents work together.** Ada can use MCP to start two helpers. Their cards appear in the workspace
   that remembers Ada. The helpers reply using `reply_to`, and Ada can read their screens.
4. **Join from an external app.** Register `facade-mcp` in Cursor. With YOLO on, the Guest can send Ada a
   message and then call `read_messages` with `{"timeout_seconds":30}` to collect replies. With YOLO off, it
   works within its own creation tree.
5. **Resume work.** Use `facade resume` to find Ada after it has stopped. `facade resume ada` continues
   the original session with the same reference and model. Reopen a VS Code workspace to resume its Pins.
