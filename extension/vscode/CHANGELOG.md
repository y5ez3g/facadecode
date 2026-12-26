# Changelog

## 0.1.7

- The panel now shows each agent on one line and uses less CPU time to update statuses in long lists. You can switch
  to **Two-line cards** under **Agent List Style**.
- Agents are grouped by folder, with pinned agents at the top. Turn off **Group Agents By Folder** for a flat list.
- **New Agent** preselects the first available CLI and the first workspace folder, or your home folder if no folder
  is open. From a folder group's menu, **New Agent Here...** preselects that folder and **Resume Agent Here...**
  lists sessions from the folder and its linked worktrees.
- Facade Code now bundles Facade Framework 0.1.1. The panel more reliably shows what you type in an agent's terminal,
  even when GitHub Copilot CLI displays an update notice.
- In `facade.json`, hover text and setting descriptions in the suggestions list are now available in 11 more languages.

## 0.1.6

- Facade Code now runs on Facade Framework, a new engine written in Rust. It handled 150 agents at once in stress
  tests, and with 10 agents it uses only 44 MB of memory.
- Six more coding CLIs are supported: Devin, Grok Build, Kiro, Qoder, Oh My Pi and GitHub Copilot CLI.
- Besides VS Code, Facade Code is now tested in Antigravity, Devin, Grok Build, Kiro and Qoder, and each of their chats
  can work with your agents.
- Your 0.1.5 agents carry over: the first time you open a workspace, they resume their saved sessions.
- **Breaking:** A Remote-SSH window now shows only the agents on that machine. To work with agents on another machine,
  add it with **Manage Machines...** first. See [Upgrade from 0.1.5](https://facadecode.com/docs/extension/upgrade/)
  for the full list of changes.

## 0.1.5

- The robots' eyes now return to the center when your pointer leaves the panel.

## 0.1.4

- Codex agents no longer stay busy after a turn has ended.
- The robots keep their gaze while you use the panel.
- The settings now include DeepSeek context-window examples for Claude Code and Codex.

## 0.1.3

- All of Facade's settings now live in one file, `facade.json`, with completion, hover help and error checks. Your
  0.1.2 settings move there automatically.
- You can add your own CLIs, or run a built-in CLI under another name, such as Claude Code with a different API.
- CLI logos and robot icons now appear in the pickers, on cards and on terminal tabs.
- API keys in `facade.json` are kept out of command lines, logs and `list_agents`.
- Installing Facade Code or the Window Component now installs both.

## 0.1.2

- Selecting text by dragging in Claude Code's fullscreen layout works again after a few seconds without typing.
- On Windows and Linux, a card's buttons stay visible after you close its gear menu.
- Every version's VSIX files are now published on GitHub Releases, with their SHA-256 values.

## 0.1.1

- New packages for Intel Macs, Linux ARM64 and Windows ARM64.

## 0.1.0

- Facade Code is out of Preview, listed as **Facade Code: Multi-Agent Orchestrator**.
- Each card shows the agent's latest message or status, and ⓘ shows its title, start time and location.
- **Rename Agent...**, **Move Up**, **Move Down** and **End Agent** are now in the card's gear menu.
- After a reload, only pinned agents' tabs open again. Other agents open when you click their cards.
- CLIs such as OpenCode now switch between light and dark with your window.

## 0.0.7

- When an agent sends a message, it learns within 30 seconds whether it was delivered or refused, and why.
- A message too long for the other agent's CLI is refused before any of it is typed.
- One editor group can now hold any number of agent tabs.
- Splitting an agent's tab now opens a plain terminal in the agent's folder.

## 0.0.6

- Closing an agent's tab no longer stops the agent. Click its card to open it again.
- Agents started by other agents appear as cards and no longer take your focus.
- A message from another agent now shows on the card, marked 📨.
- When you close a window, its agents stop after 90 seconds unless the window opens again.
- Several message and startup problems in Claude Code, Codex, Muse Code and Antigravity are fixed.

## 0.0.5

- New agents no longer fail with `Cannot create process` after updating to 0.0.4.
- Codex agents no longer stay green after their turn, and messages reach Codex while its "latest" footer shows.

## 0.0.4

- New agents start again after an update, and agents that kept running keep Facade's tools.
- On Windows, emoji show again and messages reach Codex and Muse Code.
- Muse Code agents no longer end at startup when `.mcp.json` already has a `facade` server.

## 0.0.3

- You can pin an agent at any time, and a busy agent's tab shows a spinner.
- A green dot shows while an agent works, and a red dot when something is wrong.
- Scrolling and selecting text work again after a reload.
- **Copy Agent Reference**, **Message History...**, the filter commands and **Copy Diagnostics** are removed.

## 0.0.2

- Antigravity, Muse Code, OpenCode 2 and Pi join Claude Code and Codex.
- Agents can start other agents, message each other and you, and read or type into another agent's terminal.
- **Resume Agent** brings back saved conversations, and a pinned conversation comes back with its workspace.
- With `facade.yolo` on, agents can reach the agents in every Facade window on your computer.
- On Windows, agents no longer all end at once, and they start reliably when many start together.

## 0.0.1

- The first preview: Claude Code and Codex in VS Code terminals, one panel for every agent, folders and worktrees,
  and agents that keep running across reloads.
