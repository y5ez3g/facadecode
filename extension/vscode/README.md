<div align="center">

<img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**A minimalist agent panel for IDEs, powered by the high-performance Facade Framework.**

[![Website](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com)
[![VS Code Marketplace installs](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX downloads](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![GitHub Releases downloads](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

</div>

![Facade Code in VS Code with Lead and Scout pinned and a Claude Code terminal open beside the agent list.](https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/facade-code-hero.png)

## Facade Extension

**A minimalist agent panel for your IDE.** The Facade Extension adds the Agent Panel, where you can launch agents and open their terminals alongside your files. It’s powered by Facade Framework, which is installed automatically with the extension.

👉 [Quickstart](https://facadecode.com/docs/extension/quickstart/)

### Agent Management

- **Start.** Choose a CLI in **New Agent...**, or ask an agent to launch teammates.
- **Stop.** Stop an agent from its card menu, or ask the lead to stop it.
- **Resume.** Pick up a previous conversation with **Resume Agent...**.
- **Filter.** Show agents in your workspace, selected locations, or all connected machines with **Filter Agents...**.
- **Pin & rename.** Keep important agents with your workspace and name them for their roles.
- **Connect machines.** Add a machine over SSH and work with its agents from the same panel.

<!-- GIF: Start an agent from New Agent, choose a CLI, and work in its terminal alongside project files. -->
<!-- GIF: Open Resume Agent, select a saved session, and continue the conversation. -->
<!-- GIF: Add a machine over SSH, start a remote agent, and open its terminal in the local IDE. -->

### Agent Messaging

- **Send messages.** Ask an agent to delegate tasks or send follow-ups to another agent, locally or across machines.
- **Receive messages.** Follow replies in the agent’s terminal and incoming-message previews on its panel card.

<!-- GIF: Ask an agent to start reviewer, open the teammate's terminal, then show a message and reply between the agents. -->

### Agent Use

- **Read screens.** Ask an agent to read another agent’s terminal to check its progress.
- **Type into terminals.** Let an agent type text and press keys in another agent’s terminal.

<!-- GIF: Ask the lead to read a teammate's screen, then type into its terminal and show the result. -->

## Facade Framework

**A high-performance agent collaboration framework, built in Rust.** Optimized for running many agents and keeping messages flowing.

Everyday use: **44 MB** peak Framework memory with 10 agents. Stress test: **100+ agents on a single laptop**, stable under sustained messaging load.

👉 [Performance](https://facadecode.com/docs/performance/)

## Compatibility

<p>
<strong>Supported CLIs:</strong>
<a href="https://code.claude.com/docs/en/overview"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/claude.png" alt="" width="18" height="18">&nbsp;Claude&nbsp;Code</a> ·
<a href="https://github.com/openai/codex"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/codex-dark.png"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/codex-light.png" alt="" width="18" height="18"></picture>&nbsp;Codex</a> ·
<a href="https://antigravity.google/"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity&nbsp;CLI</a> ·
<a href="https://dev.meta.ai/docs/muse-code"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/extension/media/agents/muse.png" alt="" width="18" height="18">&nbsp;Muse&nbsp;Code</a> ·
<a href="https://opencode.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/opencode-dark.png"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/opencode-light.png" alt="" width="18" height="18"></picture>&nbsp;OpenCode</a> ·
<a href="https://pi.dev/"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/pi.png" alt="" width="18" height="18">&nbsp;Pi</a> ·
<a href="https://github.com/can1357/oh-my-pi"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/extension/media/agents/omp.png" alt="" width="18" height="18">&nbsp;Oh&nbsp;My&nbsp;Pi</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/grok-dark.png"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/grok-light.png" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/devin-dark.png"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/devin-light.png" alt="" width="18" height="18"></picture>&nbsp;Devin&nbsp;CLI</a> ·
<a href="https://kiro.dev/docs/cli/"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/kiro.png" alt="" width="15" height="18">&nbsp;Kiro&nbsp;CLI</a> ·
<a href="https://qoder.com/"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/qoder.png" alt="" width="18" height="18">&nbsp;Qoder&nbsp;CLI</a> ·
<a href="https://github.com/features/copilot/cli"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/copilot-dark.png"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/copilot-light.png" alt="" width="18" height="18"></picture>&nbsp;GitHub&nbsp;Copilot&nbsp;CLI</a>
</p>

<p>
<strong>Tested IDEs:</strong>
<a href="https://facadecode.com/docs/extension/vscode/"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://facadecode.com/docs/extension/grok-build/"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/grok-dark.png"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/grok-light.png" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://facadecode.com/docs/extension/devin/"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/devin-dark.png"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/devin-light.png" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://facadecode.com/docs/extension/kiro/"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/kiro.png" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://facadecode.com/docs/extension/qoder/"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/docs/assets/readme/marketplace/qoder.png" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://facadecode.com/docs/extension/antigravity/"><img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<sub>Facade Code is an independent product and is not affiliated with, endorsed by, or sponsored by the providers of the third-party tools shown. All third-party trademarks and logos belong to their respective owners.</sub>
