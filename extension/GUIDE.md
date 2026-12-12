# Facade Code guide

Facade Code lets you start and resume coding agents from VS Code and open their terminals in editor tabs. Choose which agents stop on close or reload under **Facade Code → Stop Agents On Window Close**. You can also work with agents through the `facade` command and
MCP. See the [product documentation](../docs/product.md) for those entry points.

## Install for your workspace host

Install the Facade Code extension from the Visual Studio Marketplace or Open VSX. VS Code installs the Facade Code
Window Component with it. To install a release by hand, take the platform VSIX and the Window Component from the same
release, and use
[Extensions: Install from VSIX](https://code.visualstudio.com/docs/configure/extensions/extension-marketplace#_install-from-a-vsix)
in the workspace's window. Then run **Reload Window** from the Command Palette. Until the window reloads, it keeps
the version it started with, and the new version's icons and settings do not appear. If you select
**Restart Extensions** instead, the window may reload once by itself to show them.

The extension runs on the workspace host. That's your computer for a local folder, the remote machine for
Remote-SSH, the distribution for WSL, or the container for Dev Containers. The extension includes Facade Framework.
Install and sign in to the agent CLIs you want to use on the machine where you plan to run them. The Window
Component runs on your computer, even in a remote window. It preserves the window's identity across reloads and
closes agent tabs left behind by an earlier extension host. Without the Window Component, Facade Code leaves those
tabs open.

A window uses **Facade Code: Home** (`facade.home`) first, then `FACADE_HOME`, then `~/.facade`. The panel and
`facade list` use the same source of agent records when they share a Facade home. If `facade` is missing from the
window's terminals, choose **Install 'facade' Command in PATH...** from the panel's `...` menu.

## One panel for every agent

The **Facade Code** panel shows a card for each running managed agent that matches the filter. The agent can come
from this window, Shell, another window, or another agent. Its card leaves the panel when it ends. While Facade Code
tries to reconnect to the agent's machine, the card shows `Reconnecting…`.

A card shows the agent's name and its CLI's icon. If agents share a name, their cards show the short ID, as in
`Stylus · a3`. If two agents share both a name and an ID in **Pinned** or in the ungrouped list, their full addresses distinguish them.
**Show Agent Details** always includes the full address. The dot is green while an agent starts or works, yellow when it needs your attention, and red when it
encounters an error. The summary shows what the agent needs, an error, or its most recent input. In Contact, an icon marks
input from you (🧑‍💻), a message from another agent (📨), or a result from Facade Code (🔔). If a turn finishes
while the window is out of focus or the agent tab is in the background, Facade Code marks the agent Done until you
focus its tab or a new turn starts. The card may still show the previous input. The activity bar badge counts
visible cards with a yellow or red dot.

**Agent List Style** defaults to **Single-line list**, with each summary next to the agent’s name.
The name and ID can take up to 60% of the text area together. A long name ends with an ellipsis so the ID stays whole. Hover over
an agent to reveal **…** for **Show Agent Details**, **Pin Agent** or **Unpin Agent** when available,
**Rename Agent...**, the two **Here** commands, available moves and **Stop Agent**.
Choose **Two-line cards** to show the summary below the name, with an avatar and a separate details button.
Hover over a two-line card to pin or unpin it directly. A filled pin marks a pinned agent.
Shift+F10 opens the menu and F2 renames the agent in either style.

Use **New Agent Here...** on a card to start in the same folder on the same machine, with that CLI
highlighted if available. On a folder heading it defaults to the main folder. You can change Location
or Name before selecting a CLI. **Resume Agent Here...** lists previous agents and saved CLI sessions
in that card’s folder. On a folder heading it also includes the repository’s linked worktrees.
The **Pinned** heading offers only **Stop and Unpin All**.

**Group Agents By Folder** is on by default. Turn it off in Settings to hide all headings and show
one list. Pinned agents stay first across filters. In the single-line list, their pin gives way to **…**
on hover. Move ordinary agents across folders with **Move Up** and **Move Down**. Turning grouping
back on restores the folder order and collapsed groups.

With grouping on, select **Pinned** or any folder heading to collapse or expand its group. A folded group keeps its
right arrow. Open groups show a down arrow when hovered, focused by keyboard or showing their menu.
Folders with the same name on one machine show just enough of the parent path to tell them apart.
Remote folders also show their machine. Hover over a folder name to see its full path. Folders start
in name order. Use **…** on a heading to move a folder up or down. This workspace remembers the order
even when a folder temporarily has no agents. New folders then appear at the end.

**Pinned** stays above the folders across all filters. **Stop All in This Group** stops the agents in a folder group, excluding pinned agents. **Stop and Unpin All** stops the pinned agents and removes their pins from this workspace. Both actions take effect immediately, even when the group is collapsed.
The pin mark stays on the editor tab. A repository and its
linked worktrees share one group and one filter entry. **Show Agent Details** shows the actual working location.

**Filter Agents...** follows the panel's folder order within each machine. It remembers your last choice
in this workspace. The filter applies only to agents that are not pinned.

| Filter | Shows |
| --- | --- |
| Auto, the default in a window with a folder | This workspace's agents: those working in its folders and their worktrees |
| All, the default in a window without a folder | Every running agent on every machine Facade Code can reach |
| Folders | The agents in any folder you check, including its worktrees |

**Go to Agent...**, in the Command Palette, searches the running agents by name, CLI, folder or machine and opens the
one you choose. Opening an agent does not add it to Auto.

## Start an agent

**New Agent...** lists the CLIs you can start and highlights the one you used most recently. By default, it starts
in the last folder you used on this machine if that folder still exists. Otherwise, it uses the workspace's first
folder or, if no folder is open, your home folder. Use the controls below the list to change these details.

- **Location** groups folders by machine in the same order as **Filter Agents...**. It also includes the
  current selection and your workspace folders. Select a folder directly or open a repository to choose
  its main worktree or a linked worktree. The folder count includes all its worktrees.
  **New Worktree...** takes a branch name. The worktree is created when you start the agent.
  Use **New Location...** for an unlisted folder. If other machines are available, choose the machine first.
- **Name** sets the agent's name. Leave it blank to let Facade Code choose a name.

Choosing a CLI starts the agent, selects its card and opens its terminal. If the CLI asks whether to trust the
folder, answer it in that terminal. A start that is refused says why, with **Edit in facade.json** where
your settings file caused it. New Agent shows **No Usable CLI** where this machine has no CLI it can start.
A problem in your settings file shows once in a notification with **Edit in facade.json**.

If the connection drops during a start, check **Go to Agent...** for the agent before starting it again.

An agent another agent starts gets a card, but no tab and no focus: open it when you want.

## Open, hide or stop

Click a card, or press Enter on it, to open the agent's terminal in an editor tab. Its title is the agent's name. A
window shows an agent in one tab, which you can move to any group. Shell's `facade attach` can show the same terminal
at the same time.

Splitting or copying an agent tab opens an ordinary shell on the workspace host. The shell uses the agent's working
folder when the agent runs on that host. For an agent on a linked Facade peer, it uses the workspace host's default
folder.

| You do | What happens |
| --- | --- |
| Close the tab | The tab hides. The agent keeps running, and its card opens the tab again. Closing a tab that shows its pin also unpins the agent. |
| Choose **Rename Agent...** | The agent is renamed. Names may repeat; the reference stays. |
| Rename the tab | Only that tab is renamed, and it keeps your title until you close it. The agent keeps its name. To see the agent's name on the tab again, close the tab and open the agent. |
| **Stop Agent** | The agent stops immediately and its Pin is removed. Its folder and worktree remain. If the CLI saved a session, you can continue it with **Resume Agent...**. |
| Reload or close the window | By default, agents started, resumed or pinned in this workspace stop, along with their child agents on any machine. Select **Keep all agents running** to continue working with them after closing the window. |

**Stop Agent** from a card targets that card. From the Command Palette, it targets the last selected agent in this
window, even if a filter now hides its card.

If an agent of this workspace crashes, a notification says so, with **Resume** where it has a session and
**View Output** for its last screen. Nothing is notified when an agent finishes its turn, goes idle or ends by itself.

## Resume and Pin

**Resume Agent...** lists ended agents on this machine first, followed by ended agents on other machines and CLI
sessions saved in the workspace's folders. When you resume an ended agent, it keeps its reference and session.
Selecting a saved CLI session starts a new agent in that session.

A Pin keeps an agent on the workspace's list. When you reopen the workspace, a pinned agent that is still running
gets its tab back. If it ended and has a saved session, Facade Code tries to resume it. A Pin for an agent without
a saved session can start a new agent using the current CLI entry. If you change that entry to use a different CLI,
the new agent uses the updated entry. Pin an agent with **Pin Agent**, the card’s menu, or the tab's own pin.
The tab's pin and the agent's Pin follow each other.

| Removes a Pin | Keeps a Pin |
| --- | --- |
| **Unpin Agent** in the card menu or Command Palette, or unpinning the tab | Hiding the tab |
| Closing a tab that shows its pin | The agent's own exit, or a crash |
| **Stop Agent** in this workspace | A stop by Shell or another agent |
| A saved session its CLI no longer has | A reload or close of the window |
| The agent's record removed | The agent's record expiring |

If restoring a Pin fails, the notification explains why and offers **Unpin**. For a new restoration attempt, close
all windows for that workspace and reopen it after fixing the problem. Some failures, such as an unconfirmed start
whose retry window expired, require you to remove the Pin. Facade Code removes a Pin if its saved session is gone
and tells you. All windows for a workspace share its list of agents and Pins.

## A team that works together

Supported agent CLIs can use Facade tools to find, start, and stop agents, exchange messages, and read or type into
the terminals they can reach. Ask an agent in your own words to start a helper and report back.

- The helpers of your workspace's agents appear as cards when the filter includes them. Open a helper's tab when
  you want to see its terminal.
- A message arrives in the recipient's terminal, marked 📨 with the sender's name.
- Facade Code sends an agent a 🔔 notice when a message it sent could not be delivered, when an agent it started
  has waited for an answer or been in error for 30 seconds, and when such an agent ends without being stopped by it.
  The agent can then read the other's screen and answer, as you would.
- To send an agent a message yourself, use Shell's `facade send`.

No notification shows a message: you follow the work in the agents' terminals and cards.

## Machines and remote windows

In a Remote-SSH, WSL or Dev Containers window, Facade Code runs on the workspace host and sees its agents. Facade
Code treats that host, distribution or container as a separate machine.

To reach agents on other machines from your window, choose **Manage Machines...** in the panel's `...` menu:

| Action | What it does |
| --- | --- |
| **Add Machine...** | Asks for an SSH destination and runs Shell's `facade machine add` in a terminal, where you answer SSH. Add `--bidirectional` to let that machine connect back to this one. |
| **Sign In...** | Runs `facade machine add` again for a machine that requires you to sign in |
| **Open SSH Terminal** | Opens `ssh` to that machine |
| **Rename...** | Renames the machine |
| **Remove...** | Asks first, then removes the saved connection |

When you add a machine, Facade Code installs Facade Framework there as needed. Select the **All** filter to see
agents from connected machines. In **New Agent...**, use **Location** or **New Location...** to start an agent on
one of those machines. You can open its terminal in your window. To connect to a WSL distribution or a dev
container over SSH, configure SSH inside it first, then add it in **Manage Machines...**.

## Settings and CLI behavior

Facade Code's settings are in `facade.json` in the Facade home, by default `~/.facade/facade.json`. Choose **Open Settings** in the panel's `...` menu or the Command Palette, then **Edit in facade.json** under **Facade Code: Home**. In a remote window whose Settings open as JSON, **Open Settings** opens `facade.json` directly. A remote window opens the remote machine's file. **Facade Code: Home** (`facade.home`) overrides `FACADE_HOME`, which overrides `~/.facade`; a change applies after the window reloads. Windows that use the same Facade home share its agents.

Each start and resume reads the settings of the machine that runs the agent. Running agents keep the settings they started with. The file is JSON with comments, and every top-level field is optional.

```jsonc
{
  // Ask for each CLI's own approvals
  "yolo": false,
  "clis": {
    // A built-in, changed by its name
    "codex": { "program": "/opt/homebrew/bin/codex", "model": "my-model" },
    "pi": { "enabled": false },
    // CLIs of your own, by names of your own
    "Codex · work": { "type": "codex", "args": ["--profile", "work"] },
    "aider": { "type": "custom", "program": "aider", "args": ["--model", "sonnet"] }
  }
}
```

| Setting | Default | What it does |
|---|---|---|
| `yolo` | `true` | Runs agents without approval prompts where the CLI allows it, and lets them reach all agents their Framework can reach. Turn it off to use the CLI's own approvals and sandbox and limit each agent to its creation tree. Each start and resume reads this setting. |
| `names` | 140 built-in names | Names for agents started without one. An agent gets a name no running agent uses, while one is left. |
| `clis.<name>.type` | The built-in's own | A built-in CLI's ID (`claude`, `codex`, `agy`, `muse`, `opencode`, `pi`, `devin`, `grok`, `kiro-cli`, `qoder`, `omp`, or `copilot`) to run that CLI under settings of its own, or `custom` for any other program. Required for a name of your own. |
| `clis.<name>.icon` | The type's icon; `facade-pearl` for `custom` | A built-in CLI's ID for its logo, or one of the 16 `facade-` robots listed in the file. Cards, tabs, and pickers show it. |
| `clis.<name>.program` | The CLI's program on PATH | The program to start: a name found on PATH, or a path. Required for `custom`. |
| `clis.<name>.args` | `[]` | Arguments added to the command line, exactly as written. Options Facade Code sets itself, such as approvals, the model, and the session, are refused. |
| `clis.<name>.env` | `{}` | Environment variables: a string sets one, `null` removes one, and `${env:NAME}` reads one from the environment the agent starts with. |
| `clis.<name>.model`, `clis.<name>.effort` | The CLI's own | The model and reasoning effort new agents start with, for the CLIs that take them; a start that chooses its own wins. |
| `clis.<name>.enabled` | `true` | Whether **New Agent** offers it. Turning it off stops no agent that runs. |

Leaving a built-in out keeps its defaults. A name of your own adds a CLI that takes nothing from the built-in of its type, and **New Agent** lists it after the built-in CLIs. A `custom` program starts exactly as written: it gets no approval settings, tools, or messages, and it cannot be resumed. A mistake in the file is reported with where it is. When there is no file, Facade Code writes one with comments, all twelve built-in CLIs, and examples for another provider or a custom program. To see what an agent started with, run `facade status` with its reference in a terminal; **Install 'facade' Command in PATH...**, in the panel's `...` menu while `facade` is missing, puts the command on your PATH.

To run Claude Code on another Anthropic-compatible API, give an entry the variables Claude Code reads, its key read from your environment rather than written in the file:

```jsonc
"Claude · work": {
  "type": "claude",
  "model": "my-large-model",
  "env": {
    "ANTHROPIC_BASE_URL": "https://api.example.com/anthropic",
    "ANTHROPIC_AUTH_TOKEN": "${env:WORK_API_KEY}",
    "ANTHROPIC_API_KEY": null,
    "ANTHROPIC_DEFAULT_OPUS_MODEL": "my-large-model",
    "ANTHROPIC_DEFAULT_SONNET_MODEL": "my-large-model",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL": "my-small-model"
  }
}
```

The generated file includes three commented examples: **Claude · Other**, **Codex · Other**, and **Aider**. Uncomment any that you want. For the provider examples, replace `YOUR_PROVIDER_URL` and `YOUR_API_KEY` with your provider's address and key, and check its model names. Their comments give OpenRouter and Qwen Cloud addresses as samples; the sample model is DeepSeek V4.1 Flash. A key pasted into the file is stored in plain text. Use `${env:NAME}` to read it from the environment the agent starts with and keep it out of this file.

For Codex, the **Codex · Other** example defines its provider through `-c` options in `args` and supplies the key through `env`; no other configuration file is needed. The key then travels in the process environment, which Codex's shell snapshots may copy. You can instead keep a native profile such as `~/.codex/work.config.toml`, select it with `"args": ["--profile", "work"]`, and use its `auth` command to obtain the key without putting it in the environment. [Using another API](https://github.com/y5ez3g/facadecode/blob/main/docs/extension/spec/overview.md#using-another-api) shows both Codex setups and the other CLIs.

A start from VS Code uses the environment of the editor's terminals, including
`terminal.integrated.env` and the default profile's `env`.

## Keyboard shortcuts

Every command can be bound in **Keyboard Shortcuts**. If your `keybindings.json` names commands of earlier versions, use `facade.stopAgent` for `facade.closeAgent`, `facade.resumeAgent` for `facade.history` and `facade.continueSession`, and `facade.goToAgent` for `facade.showActiveAgents`.

## Upgrading your workspace

When you first open a workspace from 0.1.5 in the updated extension, Facade Code stops that workspace's running
legacy agents. After confirming each exit, it tries to resume the same saved session in Facade Framework. This
includes pinned and unpinned agents. An agent without a saved session starts again in the same folder, with the same
CLI and name. Pins carry over. A new process resumes the conversation, so commands that were running during the
upgrade may have been interrupted.

The update introduces Facade Framework, the new Rust engine. Recovered agents keep their names. If an agent could not
be restored, the `Facade Code` log in the Output panel says why, including any exit the upgrade could not confirm. If the log
confirms that an agent stopped, you can look for its session in **Resume Agent...**. Other workspaces upgrade
independently. Windows showing the same workspace share one migration.

## When something goes wrong

- If Facade Code cannot start in a window, the panel and a notification give the startup error and available actions.
  When Windows reports a protection block, **Learn More** opens facadecode.com's
  [Windows Security page](https://facadecode.com/docs/extension/windows-security/). [Windows Security](#windows-security)
  below sums it up.
- The `Facade Code` log in the Output panel records connections, the upgrade from 0.1.5 and failed starts.
- If an action fails, the notification explains what failed and why. If your settings caused the failure, select
  **Edit in facade.json**.
- When a window loses its connection to the agents, cards say `Reconnecting…` and open terminals show a message on
  the last line. The window tries to reconnect automatically. Anything you type in an agent terminal before it
  reconnects is discarded. If automatic reconnection ends or the agent updates stop, the panel can keep showing
  its last state. Run **Reload Window** to reconnect and fetch the current state.

## Status and Known Limitations

[Acceptance](../docs/extension/quality/acceptance.md) lists the test scenarios, supported platforms, and requirements
for recording results. Each recorded result applies to the build, editor version, and platform it names.

### Windows Security

Windows Security can quarantine the background program that Facade Code needs to start. Open **Windows Security → Virus & threat protection → Protection history** and check whether the entry names the Facade Code extension. Update your security intelligence and reinstall the extension from its official distribution. If the block persists on a managed machine, share the detection name with your administrator. [Microsoft’s Protection History guide](https://support.microsoft.com/en-us/windows/security/windows-security/protection-history-in-the-windows-security-app)
