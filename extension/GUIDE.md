# Facade Code guide

Facade Code runs coding CLIs as agents. It starts each CLI in a terminal it keeps, so the agents keep running when a
window reloads or closes. In VS Code, Facade Code shows them in a panel, starts and resumes them from VS Code's own
pickers, and opens their terminals in editor tabs. The [product documentation](../docs/product.md) covers its other
ways in: the `facade` command and MCP.

## Install for your workspace host

Install the Facade Code extension from the Visual Studio Marketplace or Open VSX. VS Code installs the Facade Code
Window Component with it. To install a release by hand, take the platform VSIX and the Window Component from the same
release, and use
[Extensions: Install from VSIX](https://code.visualstudio.com/docs/configure/extensions/extension-marketplace#_install-from-a-vsix)
in the workspace's window.

The Facade Code extension runs where the workspace runs: on your computer for a local folder, on the remote machine
in a Remote-SSH, WSL or dev container window. Its package carries everything Facade Code needs on that platform; there
is nothing else to install. The Window Component always runs on your own computer, even for a remote window. It
keeps the window's identity across reloads and closes agent tabs an earlier extension host left behind. Facade Code
works without it, leaving such tabs open.

A window uses the folder **Facade Code: Home** (`facade.home`) names as its Facade home, where you set it; else the
folder `FACADE_HOME` names; else `~/.facade`. With the same Facade home, Shell's `facade list` and the window's
panel show the same agents. To use `facade` in the window's terminals, choose
**Install 'facade' Command in PATH** in the panel's `...` menu; it is offered while `facade` is missing.

## One panel for every agent

The **Facade Code** panel shows a card for each running agent its filter selects, whoever started it: you, Shell,
another window or another agent. A card leaves the panel as soon as its agent ends. While an agent's machine cannot be
reached, its card stays and says `Reconnecting…`.

A card shows the agent's name and its CLI's icon. Where two agents share a name, the card adds the agent's reference,
such as `a3@devbox`. The dot lights only for what you may need to act on: green while the agent starts or works,
yellow while it requires your attention, red for an error. The second line says what the agent requires, an error,
or the last thing sent to it: 🧑‍💻 from you, 📨 from another agent, 🔔 for a result Facade Code sends. A card
whose turn ended while you were not looking says Done until you look at its tab. The activity bar's badge counts the
shown cards whose dot is yellow or red.

Hover over a card for its buttons: ⓘ opens its details (the terminal title its CLI set, its reference, when it
started and where it works), the gear opens its menu, and the pin button pins or unpins it. The menu has
**Rename Agent...**, **Move Up**, **Move Down** and **Stop Agent**. Pinned cards come first, in their own order.
From the keyboard, Shift+F10 opens a card's menu, F2 renames it, and **Show Agent Details** opens its details.

**Filter Agents...** chooses what the panel shows:

| Filter | Shows |
| --- | --- |
| Auto, the default | This workspace's agents: those working in its folders and their worktrees, those it started or resumed and the agents they started, and its pinned agents |
| All | Every running agent on every machine Facade Code can reach |
| Locations | The agents working in the folders you check |

**Go to Agent...**, in the Command Palette, searches the running agents by name, CLI, folder or machine and opens the
one you choose. Opening an agent does not add it to Auto.

## Start an agent

**New Agent...** lists the CLIs you can start, the one you used last under the cursor. It starts where you last
started an agent on this machine, else in the workspace's first folder, else in your home folder. Below the CLIs:

- **Location** lists the workspace's folders and the folders where agents run, on every machine. **New Location...**
  takes a folder on this machine or a path on another machine. In a Git repository, it then asks for a branch: give
  one, and the agent starts in a new worktree on it; leave it blank to use the repository itself.
- **Name** names the agent. Leave it blank, and Facade Code names it.

Choosing a CLI starts the agent, selects its card and opens its terminal. If the CLI asks whether to trust the
folder, answer it in that terminal. A start that is refused says why, with **Edit in facade.json** where
your settings file caused it. New Agent shows **No Usable CLI** where this machine has no CLI it can start,
and **Invalid Configuration** where your settings file has a problem.

An agent another agent starts gets a card, but no tab and no focus: open it when you want.

## Open, hide or stop

Click a card, or press Enter on it, to open the agent's terminal in an editor tab. Its title is the agent's name. A
window shows an agent in one tab, which you can move to any group. Shell's `facade attach` can show the same terminal
at the same time.

| You do | What happens |
| --- | --- |
| Close the tab | The tab hides. The agent keeps running, and its card opens the tab again. Closing a tab that shows its pin also unpins the agent. |
| Rename the tab, or choose **Rename Agent...** | The agent is renamed. Names may repeat; the reference stays. |
| **Stop Agent** | The agent stops at once and its Pin goes. Its session, folder and worktree stay, so Resume Agent can bring it back. |
| Reload or close the window | No agent stops. The next window shows them, and reopens the pinned agents' tabs. |

If an agent of this workspace crashes, a notification says so, with **Resume** where it has a session and
**View Output** for its last screen. Nothing is notified when an agent finishes its turn, goes idle or ends by itself.

## Resume and Pin

**Resume Agent...** lists this machine's ended agents first, then those of your other machines, then the sessions
your CLIs saved themselves in the workspace's folders. Choosing an ended agent brings it back with its reference and
session. Choosing a saved session starts a new agent in it.

A Pin keeps an agent on the workspace's list: when the workspace opens again, a pinned agent that still runs is
opened, one that ended is resumed, and its tab comes back where it was. Pin an agent with **Pin Agent**, the card's
pin button or the tab's own pin, from the moment its card shows. The tab's pin and the agent's Pin follow each other.

| Removes a Pin | Keeps a Pin |
| --- | --- |
| **Unpin Agent**, the pin button, or unpinning the tab | Hiding the tab |
| Closing a tab that shows its pin | The agent's own exit, or a crash |
| **Stop Agent** in this workspace | A stop by Shell or another agent |
| A saved session its CLI no longer has | A reload or close of the window |
| The agent's record removed | The agent's record expiring |

A Pin that cannot be resumed says why, with **Unpin**; the next opening tries it again. A Pin whose saved session is
gone is removed, and a notification says so. The windows of one workspace share its list of agents and its Pins.

## A team that works together

Facade Code gives every agent tools to find, start and stop agents, send messages, read another agent's screen
and type into it. You do not need special commands: ask an agent in your own words to start a helper and to report
back.

- An agent's helpers appear as cards in your window, without tabs, and Auto keeps them in view.
- A message arrives in the recipient's terminal, marked 📨 with the sender's name.
- Facade Code sends an agent a 🔔 notice when a message it sent could not be delivered, when an agent it started
  has waited for an answer or been in error for 30 seconds, and when such an agent ends without being stopped by it.
  The agent can then read the other's screen and answer, as you would.
- To send an agent a message yourself, use Shell's `facade send`.

No notification shows a message: you follow the work in the agents' terminals and cards.

## Machines and remote windows

In a Remote-SSH window, Facade Code runs on the remote host, with that host's agents. A window
opened in WSL or in a dev container does the same there. Each is a machine of its own.

To reach agents on other machines from your window, choose **Manage Machines...** in the panel's `...` menu:

| Action | What it does |
| --- | --- |
| **Add Machine...** | Asks for an SSH destination and runs Shell's `facade machine add` in a terminal, where you answer SSH |
| **Sign In...** | Runs `facade machine add` again for a machine that requires you to sign in |
| **Open SSH Terminal** | Opens `ssh` to that machine |
| **Rename...** | Renames the machine |
| **Remove...** | Asks first, then removes the saved connection |

A machine you add needs no VS Code: Facade Framework, the part of Facade Code that runs agents, is installed there when
needed. The agents of connected machines appear in the panel (All shows them), New Agent's **Location** and
**New Location...** start agents there, and their terminals open in your window as local ones do. To reach a WSL
distribution or a dev container from outside, configure SSH inside it and add it the same way.

## Settings and CLI behavior

Choose **Open Settings** to open Facade Code's settings, then **Edit in facade.json** to open the settings file
of the window's machine. See the [settings in the README](README.md#settings) for its fields and examples, and
[Using another API](../docs/extension/spec/overview.md#using-another-api) to run a CLI against another provider.

- Each start and resume reads the settings file of the machine it runs on; a running agent keeps what it read.
- `yolo`, on by default, runs agents without approval prompts where the CLI allows it, and lets agents reach every
  agent. With it off, an agent uses its CLI's own approvals and sandbox and reaches only its own creation tree.
- An entry of your own, such as Codex with a separate profile, or a `custom` program, appears in New Agent after the
  built-in CLIs.
- A start from your window on this machine takes the environment the editor's terminals have, including
  `terminal.integrated.env` and the default profile's `env`.

## Upgrading from 0.1.5

The first time a window opens Facade Extension 0.1.6, Facade Code moves that workspace's agents over by itself. It
stops the agents 0.1.5 ran for this workspace, resumes each one that has a session, and keeps their Pins. One
notification says how many it resumed, such as `Facade Extension updated. 3 agents resumed.`, and how many it could
not. Other workspaces' agents keep running until a window of theirs opens 0.1.6.

## When something goes wrong

- If Facade Code cannot start in a window, the panel and a notification say why, with **Show Log** for the details and
  **Reload Window** where a reload can help. On Windows, a program Windows Security blocked says so, with
  **Learn More**.
- The `Facade Code` log in the Output panel records connections, the upgrade from 0.1.5 and failed starts.
- A failure of something you did says `Could not {action} {agent}: {reason}.`, with **Edit in facade.json** where
  your settings file caused it.
- When a window loses its connection to the agents, cards say `Reconnecting…` and open terminals say so on their last
  row. Keys typed meanwhile are not sent. The window reconnects by itself.

## Status and Known Limitations

[Acceptance](../docs/extension/quality/acceptance.md) records the tested editor versions, platforms and journeys, and
what has not been run. Each result covers only the build it names.
