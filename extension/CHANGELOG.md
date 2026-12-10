# Changelog

## Unreleased

### Breaking changes

- Stop workspace agents and their child agents across machines by default when closing or reloading a window.
  Select **Keep all agents running** to disable this. ([#134](https://github.com/y5ez3g/facadecode/pull/134))

### Added

- Offer **Open Settings** in **New Agent...** when no CLI is available on this machine. ([#134](https://github.com/y5ez3g/facadecode/pull/134))
- Show a one-time introduction to the Rust engine after an incompatible upgrade. ([#134](https://github.com/y5ez3g/facadecode/pull/134))

### Changed

- Rewrite the README around the Agent Panel, Agent Use and Agent Mesh, and describe Facade Code in the store as
  running coding agents in a modern panel built for IDEs. The settings move to the guide.
  ([#141](https://github.com/y5ez3g/facadecode/pull/141))
- Call the extension **Facade Code: Your Modern Agent Panel** in the editor and the Marketplace.
  ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Show **All** by default in a window without a folder and **Auto** in one with a folder, also when you uncheck
  every row of **Filter Agents...**. ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Say **Action required:** on a card with the CLI's words, or `check terminal`, for any wait, and **Error:** before
  every error. ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Sum up every wait in a card's 🔔 line as `requires attention`, and every error as `encountered an error`.
  ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Describe an agent's location in **Resume Agent...** and **Go to Agent...** in words alone, without an icon.
  ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Rename only the tab when you rename an agent's tab: it keeps your title until it closes. **Rename Agent...**
  renames the agent. ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Draw the Facade Code icon in the Activity Bar in the editor's own icon color, as its other icons are drawn.
  ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Explain each `facade.json` setting more clearly when you hover over it.
  ([#137](https://github.com/y5ez3g/facadecode/pull/137))
- Show what went wrong and what to do next in error messages. ([#134](https://github.com/y5ez3g/facadecode/pull/134))

- **Auto** shows the agents working in this workspace's folders and their worktrees, and the agents pinned in it.
  An agent you unpin leaves **Auto** unless it works in one of those folders.
  ([#132](https://github.com/y5ez3g/facadecode/pull/132))
- **New Agent...** lists only the CLIs you can start. A problem in your settings file shows once in a notification
  with **Edit in facade.json**. ([#132](https://github.com/y5ez3g/facadecode/pull/132))
- The panel's title bar shows **Filter Agents...**, **Resume Agent...** and **New Agent...** once Facade Code is ready.
  ([#132](https://github.com/y5ez3g/facadecode/pull/132))
- An agent's details show its session name, or `-` until the CLI names the session.
  ([#132](https://github.com/y5ez3g/facadecode/pull/132))
- When two agents share a name, the card keeps the name whole and shortens the agent reference after it.
  ([#132](https://github.com/y5ez3g/facadecode/pull/132))
- Cards no longer show a focus frame. ([#132](https://github.com/y5ez3g/facadecode/pull/132))
- **Add Machine...** accepts `--bidirectional` anywhere in what you type.
  ([#132](https://github.com/y5ez3g/facadecode/pull/132))

### Fixed

- Show Facade Code's icons right after an update, before the window reloads: VS Code dropped icons whose names the
  previous version also used. ([#141](https://github.com/y5ez3g/facadecode/pull/141))
- Stop running **Add Machine...** again each time VS Code starts, which asked for Windows administrator permission
  again for a two-way connection. ([#141](https://github.com/y5ez3g/facadecode/pull/141))
- **Devin:** Line up the rows of **New Agent...**, **Resume Agent...** and **Go to Agent...**, and say counts in
  words in **Filter Agents...** and the **Location** step of **New Agent...**.
  ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Show the folder, repository and worktree icons of location rows in editors whose own icons lack them.
  ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Open a new agent's tab in the active editor group, even where the editor has locked that group.
  ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Show an agent's whole name on its tab from the moment it opens, not its first word or a lone spinner frame.
  ([#140](https://github.com/y5ez3g/facadecode/pull/140))
- Show current folder names in agent pickers, and matching folder, repository, or worktree icons in card details.
  ([#134](https://github.com/y5ez3g/facadecode/pull/134))
- Preserve the names of pinned and unpinned agents when upgrading from 0.1.5. ([#134](https://github.com/y5ez3g/facadecode/pull/134))
- Upgrading from 0.1.5 starts an agent without a saved session again, in the same folder with the same CLI and
  name, and keeps its Pin. ([#132](https://github.com/y5ez3g/facadecode/pull/132))
- **New Agent...** and its **Location** step work in a window whose workspace folder was deleted.
  ([#132](https://github.com/y5ez3g/facadecode/pull/132))

## 0.1.6

Facade Extension 0.1.6 includes Facade Framework 0.0.3.

### Added

- Run your agents on macOS, Windows, and Linux. They keep running when you reload or close a VS Code window. The
  panel and the `facade` command can find agents through Facade Framework, subject to the panel's filter.
- The extension package includes Facade Framework. Install and sign in to the agent CLIs you want to use.
- To use `facade` in VS Code terminals, choose **Install 'facade' Command in PATH** from the panel's `...` menu.
  Run `facade list` to list agents in the terminal.
- Connect machines over SSH with **Manage Machines...**. Facade Code installs Facade Framework on those machines as
  needed. You can see their agents in the panel and use **New Agent...** to start agents there, including in a new worktree.
- Choose what the panel shows with **Filter Agents...**: **Auto**, this workspace's agents; **All**, every agent on
  every machine; or the locations you check.
- Open any running agent with **Go to Agent...**, including agents started from a terminal or by other agents.
- Resume ended agents and the sessions your CLIs saved in your folders with **Resume Agent...** or `facade resume`.
- Open the same running agent in multiple VS Code windows and in a terminal with `facade attach` at the same time.
- Pin an agent from its card, the Command Palette or its tab's own pin: when the workspace opens again, its pinned
  agents run again, on other machines too, and their tabs come back where they were.
- Start Devin, Grok Build, Kiro, Qoder, Oh My Pi and GitHub Copilot CLI, beside Claude Code, Codex, Antigravity, Muse
  Code, OpenCode and Pi.
- Let apps that support MCP join as Guests with `facade-mcp` and exchange messages with your agents.
- On Windows, `facade.exe` and `facade-mcp.exe` are signed by the publisher.

### Changed

- When you first open a workspace with 0.1.6, Facade Code stops its running 0.1.5 agents and tries to resume their
  saved sessions after confirming they exited. This includes pinned and unpinned agents. Legacy Pins without a
  saved session are skipped.
- Close an agent's tab to hide it: the agent keeps running, and its card opens the tab again. Closing a pinned tab also
  unpins the agent.
- **Stop Agent** stops the agent at once and removes its Pin, and **Resume Agent...** can bring it back. A card leaves
  the panel when its agent ends.
- Show the agents other agents start as cards, without opening their tabs or taking focus.
- Run Facade Code's tools for an agent without a Node.js process of its own.
- Let an idle machine sleep until a command needs it.
- In a remote window, run agents on the remote machine, and clean up stale terminal tabs through the Facade Code
  Window Component.

### Removed

- **Dismiss Agent**: a card leaves by itself when its agent ends.
- **Continue Session...**: **Resume Agent...** lists the sessions your CLIs saved.
- **Show Agent Launch...**: run `facade status` with the agent's reference.
- Automatic import of settings saved by version 0.1.2.

## 0.1.5

Released on 2026-11-13.

### Fixed

- Fix the robots' eyes not returning to the center when the pointer leaves the panel.

## 0.1.4

Released on 2026-11-13.

### Added

- Add DeepSeek context-window examples for Claude Code and Codex.

### Changed

- Keep the robots' gaze while you use the panel.

### Fixed

- **Codex:** Fix agents that stayed busy after a turn ended.

## 0.1.3

Released on 2026-11-11.

### Added

- Keep Facade's settings in one file, `facade.json` in the Facade home, with completion, hover help and checks.
- Open it with **Open Settings** or **Edit in facade.json**, which creates the file if needed.
- Add your own CLIs, or a built-in CLI under another name, such as Claude Code with a different API.
- Keep a built-in CLI's tools, folder trust, status, Resume and Pin when it runs under another name.
- Show the line and column of an error in the file. An error in one entry makes only that entry unavailable.
- Show six CLI logos and 16 robot icons in New Agent, Resume, Go to Agent, cards and terminal tabs.
- Choose the Facade home with **Facade: Home**, ahead of `FACADE_HOME` and `~/.facade`.

### Changed

- Move your 0.1.2 settings into a new `facade.json` on first read, never over an existing file, and mark the old
  settings as deprecated.
- Apply a saved `facade.json` to agents started afterwards.
- Keep API keys from `facade.json` off command lines, logs and `list_agents`.
- Install Facade Code and the Window Component together when you install either one.

### Fixed

- **Codex:** Fix the red dot on Codex started with another API key under another name.

## 0.1.2

Released on 2026-11-08.

### Changed

- Publish each version's VSIX files for all six platforms, with the Window Component and their SHA-256 values, on
  GitHub before VS Code Marketplace and Open VSX.
- Add the original files of earlier versions to GitHub Releases.

### Fixed

- Fix selecting text by dragging in Claude Code's fullscreen layout after a few seconds without typing. The fix
  applies to every CLI and platform.
- **Windows and Linux:** Keep a card's buttons visible when you close its gear menu by clicking the card.

## 0.1.1

Released on 2026-11-07.

### Added

- Add packages for Intel Macs, Linux ARM64 and Windows ARM64.

## 0.1.0

Released on 2026-11-06.

### Added

- Show your latest message, another agent's message or Facade's status on each card's second line.
- See a conversation's title and an agent's name, start time, location and path with the ⓘ button.

### Changed

- Remove the Preview mark. On VS Code Marketplace and Open VSX, the listing is now called Facade Code: Multi-Agent
  Orchestrator.
- Replace **Close Agent** with **End Agent**. You can still resume the conversation.
- Put **Rename Agent...**, **Move Up**, **Move Down** and **End Agent** in the card's gear menu. A right click on a
  card opens nothing.
- Take conversation titles from each CLI's own conversation store instead of terminal titles.
- Open only pinned agents' tabs after a reload or restart. Other agents' tabs open when you click their cards.
- Show only main checkouts and worktrees as locations. A conversation in a subfolder shows the one it belongs to.
- Show each agent's ID, location and title in **Go to Agent**, without its state.
- Show times under 30 seconds as `just now`.
- Make the green dot breathe again, and keep it still where your system reduces motion.
- Switch CLIs such as OpenCode between light and dark with your window.

## 0.0.7

Released on 2026-11-04.

### Changed

- Report within 30 seconds whether a message between agents was delivered, refused or could not be confirmed, and
  why.
- Return the current delivery state when a message is retried with the same `request_id`, without typing it again.
- Refuse a message too long for the other agent's CLI before typing anything.
- Wait up to 120 seconds when an agent starts or stops another agent.
- Show an agent's tab when you pin or unpin it from its card, the Command Palette or a key.
- Mark tabs right away when Facade pins or unpins them itself, such as after a reload.
- Keep any number of agent tabs open in one editor group.
- Open an ordinary terminal in the agent's folder when you split or copy an agent's tab, instead of starting another
  agent.

### Removed

- Remove the `facade.collaboration.waitSeconds` setting.

### Fixed

- Detect unsent text more reliably, including colored text and while a CLI redraws its screen.

## 0.0.6

Released on 2026-11-04.

### Changed

- Keep an agent running when you close its tab. Click its card or use **Go to Agent** to open it again, and
  **Close Agent** to end it.
- Show agents that other agents start as cards only, without opening their tabs or taking your focus.
- Start a new agent with the same CLI and folder when you split an agent's tab.
- Show the words of another agent's message on the card, marked 📨.
- Show each agent's name on its card, and its location in the hover.
- Stop repeating the folder's name in a window with one plain folder.
- Start agents from other agents without waiting for the first task to go in.
- End a local window's agents 90 seconds after you close it, unless you reopen its folder or workspace.
- **OpenCode:** Turn off the session tab strip for agents Facade starts.

### Fixed

- **Claude Code:** Fix agents stuck red with "Waiting for first CLI activity report" when many started at once.
- **Codex:** Fix `]10;rgb:…` typed into an agent, which interrupted its turn.
- **Codex:** Deliver messages while Codex shows "Earlier messages available."
- **Muse Code:** Fix messages that came back as 🔔 results.
- **Antigravity:** Fix "Cannot work with other agents" after the Facade Code app changed Facade's plugin file.
- **Antigravity:** Stop asking to trust a folder that Facade had already trusted.
- Keep a rename or a new conversation made while an agent's CLI was still starting.
- Fix the pale ring around avatars and the rim on status dots at 125% or 150% display scaling.

## 0.0.5

Released on 2026-11-03.

### Fixed

- Fix new agents failing with `Cannot create process` after updating to 0.0.4.
- **Codex:** Fix agents that stayed green after their turn.
- **Codex:** Deliver messages while its "latest" footer is showing.
- Fix smaller problems with pins, translations and error messages.

## 0.0.4

Released on 2026-11-03.

### Fixed

- Fix Facade's tools for agents that kept running during an update.
- **Muse Code:** Fix agents that ended at startup when the folder's `.mcp.json` already had a `facade` server.
- **Windows:** Fix missing emoji and undelivered messages in Codex and Muse Code.
- Fix new agents failing to start after an update.

## 0.0.3

Released on 2026-11-03.

### Added

- Pin an agent at any time, even before its first message.
- Show a spinner on a busy agent's tab.

### Changed

- Show a green dot while an agent starts or works, and a red dot when something is wrong.
- Show the latest message you or another agent sent on the card.
- Close one agent's tab without a question. Closing several tabs together still asks once.
- Add new cards at the bottom of the list.
- Load saved conversations in **Resume Agent** faster.
- Stop drawing a frame around a card when you right-click it.

### Removed

- Remove **Copy Agent Reference**, **Message History...**, **Clear Filter**, **Filter by This Location**,
  **Filter by This Folder** and **Copy Diagnostics**.

### Fixed

- Fix scrolling and selecting text after a reload.
- **Codex, Antigravity and Muse Code:** Fix agents that could not work with other agents where another Facade had left
  its files.
- Fix `aN;NaNm` typed into an agent after you clicked a file link in its terminal.
- Fix the gap between a pinned card's pin and a shortened name.

## 0.0.2

Released on 2026-11-01.

### Added

- Add Antigravity, Muse Code, OpenCode 2 and Pi alongside Claude Code and Codex.
- Let agents start other agents in any folder or new worktree and give them a first task.
- Let agents send each other messages, and message you with a notification.
- Let agents read another agent's terminal, type into it and press keys.
- Resume saved conversations in their original CLI and working location with **Resume Agent**.
- Pin conversations so they return when the workspace opens again.
- Let agents reach agents in every Facade window on your computer, local and Remote - SSH, when `facade.yolo` is on.
- Accept a `request_id` in `start_agent` and `send_message`, so a retry returns the first answer instead of a second
  agent or message.
- Tell an agent once when an agent it started waits 20 seconds for permission, an answer or a sign-in.
- Add **Copy Diagnostics**, which copies versions, agents and Facade's log without sending anything.
- Add **Message History...**, which shows the messages of this window's agents.
- Show how long ago a working agent's CLI reported work.
- Add the `facade.collaboration.enabled` and `facade.collaboration.waitSeconds` settings.

### Changed

- Skip approval prompts for starting, stopping and messaging agents when `facade.yolo` is off.
- Wait up to a minute for the Window Component during a first install in a remote window.
- Start agents with the environment a VS Code terminal gets, without VS Code's internal variables.
- Keep agents started before the update, and number new agents after them.
- Stop trusting your home folder, a folder above it or a drive's root for Claude Code.
- **OpenCode:** Show OpenCode 1.x as unavailable, with how to update to OpenCode 2.

### Fixed

- **Windows:** Fix the background process crashing when agents ended, which ended every agent.
- **Windows:** Fix agents that did not start when many started within seconds.
- **Windows:** Start Claude Code without its trust question in new folders and worktrees.
- **Windows:** Give Muse Code Facade's tools without changing your `.mcp.json`.
- **Windows:** Keep a worktree that links to another folder when Git is older than 2.54, instead of deleting it.
- Close agents in a worktree's subfolders before deleting the worktree.
- **Codex:** Start without the update question that held back the first task.
- **Claude Code:** Fix the first agent waiting at the welcome of Claude Code's VS Code extension.
- **Antigravity:** Load Facade's tools in time for the first task.
- Deliver messages sent while a window reloads, or tell their senders.

## 0.0.1

Released on 2026-10-30.

First preview: Claude Code and Codex in VS Code terminals, with one panel for every agent, folders and worktrees, and
agents that keep running across reloads.
