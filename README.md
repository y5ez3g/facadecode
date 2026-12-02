<div align="center">

<img src="extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**The multi-agent orchestrator for VS Code.**

Run each agent's own CLI, edit code, and review changes in the same IDE window. Use your existing accounts and coding plans, and let agents collaborate across windows and machines.

[![Website: facadecode.com](https://img.shields.io/badge/Website-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: install](https://img.shields.io/badge/VS%20Code%20Marketplace-install-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: install](https://img.shields.io/badge/Open%20VSX-install-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: download the IDE](https://img.shields.io/badge/Releases-download%20the%20IDE-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: report a bug](https://img.shields.io/badge/Issues-report%20a%20bug-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

**English** · [简体中文](docs/locales/zh-CN/README.md) · [繁體中文](docs/locales/zh-TW/README.md) · [Português (Brasil)](docs/locales/pt-BR/README.md) · [Español](docs/locales/es/README.md) · [Русский](docs/locales/ru/README.md) · [Deutsch](docs/locales/de/README.md) · [日本語](docs/locales/ja/README.md) · [Bahasa Indonesia](docs/locales/id/README.md) · [Français](docs/locales/fr/README.md) · [한국어](docs/locales/ko/README.md) · [Türkçe](docs/locales/tr/README.md) · [Tiếng Việt](docs/locales/vi/README.md) · [Polski](docs/locales/pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![Watch the 2-minute demo on facadecode.com](docs/assets/readme/demo-poster.jpg)](https://facadecode.com)

## Install

```sh
code --install-extension facade.facadecode
```

Or install **Facade Code** from the [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) or [Open VSX](https://open-vsx.org/extension/facade/facadecode). Use desktop VS Code. Packages are available for macOS, Linux, and Windows on both x64 and arm64.

The extension includes Facade Framework. Install the agent CLI you want to use on the machine where it will run, and sign in there if the CLI requires it. See the [supported CLI types](extension/README.md#supported-agent-clis).

> **Agents run without approval prompts by default where the CLI allows it.** Turn off `yolo` on the machine that runs the agent to use the CLI's own approvals and sandbox. Each start or resume reads the current setting. See the [extension README](extension/README.md#install).

## Agent Panel

**Work with code and agents in the same window.**

Facade Code runs each agent's own CLI in an editor terminal beside your files, using the CLI's tools and account. The panel shows running managed agents that match its current filter.

- **Open the terminal from the agent's card.** Closing a terminal tab leaves the agent running. Closing a pinned tab also removes its Pin from the workspace. Click the card to reopen the terminal.
- **Track each agent's status.** Cards show activity, requests for attention, or errors, and can show the most recent input. Open a card's details for the session name or terminal title, agent reference, start time, and location. Agents keep running through window reloads.
- **Choose a folder or worktree.** Run agents in a chosen folder or create a Git worktree to keep changes separate. Pin an agent to reopen its tab or try to restore it when the workspace reopens. A Pin without a saved session can start a new agent using the current CLI entry. Use **Resume Agent...** to continue a saved session. See [how Pin and Resume work](extension/GUIDE.md#resume-and-pin).

## Agent Use

**Delegate tasks and let agents work together.**

Once a supported CLI connects to Facade's MCP tools, its agent can start other agents. Within its reach, it can also find or stop agents, exchange messages, read their screens, and type or press keys in their terminals.

- **Start agents.** Have an agent choose a configured CLI, a reachable machine, and a folder or new worktree for another agent, then give it its first task.
- **Send messages.** Facade Code pastes a message as a single block. If pending input or a prompt blocks it, delivery waits for the input to clear and reports a failure if it cannot send. From a terminal, use `facade send` to send a message and optionally wait for the linked reply.
- **Help a waiting agent.** Read its terminal or type an answer. When a child agent spends 30 seconds waiting for a recognized kind of input or 30 seconds in an error state, Facade Code notifies the agent that started it.

## Agent Mesh

**Connect agents across windows and machines.**

Windows that share a Facade home use the same Framework agent records. To work with agents on another machine, connect it through **Manage Machines...**.

- **Work across windows.** The default **Auto** filter shows agents associated with the workspace. **All** shows running managed agents on reachable machines. With `yolo` on, an agent can act on agents its Framework can reach. With it off, the agent reaches only its own creation tree.
- **Remote workspaces.** In a [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh) window, the workspace extension runs on the SSH host and uses its files, tools, and accounts. To reach another machine, add a Facade connection from that host. The linked machine can run Facade Framework and your chosen CLI without VS Code. See [how to connect a machine](extension/GUIDE.md#machines-and-remote-windows).
- **Coordinate from your phone.** Connect the Claude mobile app to a Claude Code session on your computer using [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control). That session can coordinate other agents through Facade Code and report progress back to your phone.

<sub>Remote Control requires a supported Claude Code version, an eligible plan, and full-scope sign-in. See its [setup requirements](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Facade Code IDE (Preview)

**Multiple projects. One window.**

Organize projects, feature worktrees, and agent teams in a dedicated workspace bar. Switch between projects with their relevant files and terminals, while agents continue working in the background.

Download the IDE preview: [macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [All releases](https://github.com/y5ez3g/facadecode/releases)

The IDE is a fork of VS Code that installs alongside your existing editor and shares nothing with it: settings, extensions, and the `facade` command are completely separate. Its extensions come from [Open VSX](https://open-vsx.org); a few proprietary Microsoft extensions, such as Remote Development and C/C++, run only in official Microsoft builds. Architecture and specifications are in [`docs/ide/`](docs/ide/).

## Building from Source

- **Extension:** Provide [`extension/AGENTS.md`](extension/AGENTS.md) to your coding agent to build the package.
- **IDE:** Provide [`docs/ide/RELEASE.md`](docs/ide/release.md) to your coding agent to build the application.

For contribution guidelines and branch discipline, see [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`docs/ide/ENGINEERING.md`](docs/ide/engineering.md).

## Feedback

- **Bugs & ideas**: [GitHub Issues](https://github.com/y5ez3g/facadecode/issues), or **Help > Report Issue** in the IDE.
- **Security vulnerabilities**: Please report privately according to [`SECURITY.md`](SECURITY.md).

## License

MIT. See [`LICENSE.txt`](LICENSE.txt). The IDE is a fork of VS Code and keeps VS Code's MIT notice in [`ide/LICENSE.txt`](ide/LICENSE.txt).

<sub>Facade Code is an independent product and is not affiliated with, endorsed by, or sponsored by the providers of the third-party tools shown. All third-party trademarks and logos belong to their respective owners.</sub>
