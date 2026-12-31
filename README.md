<div align="center">

<img src="extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**A high-performance agent collaboration framework with a minimalist agent panel for IDEs.**

[![Website](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com)
[![VS Code Marketplace installs](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX downloads](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![GitHub Releases downloads](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

**English** · [简体中文](docs/locales/zh-CN/README.md) · [繁體中文](docs/locales/zh-TW/README.md) · [Português (Brasil)](docs/locales/pt-BR/README.md) · [Español](docs/locales/es/README.md) · [Русский](docs/locales/ru/README.md) · [Deutsch](docs/locales/de/README.md) · [日本語](docs/locales/ja/README.md) · [Bahasa Indonesia](docs/locales/id/README.md) · [Français](docs/locales/fr/README.md) · [한국어](docs/locales/ko/README.md) · [Türkçe](docs/locales/tr/README.md) · [Tiếng Việt](docs/locales/vi/README.md) · [Polski](docs/locales/pl/README.md)

</div>

![Facade Code in VS Code with Lead and Scout pinned and a Claude Code terminal open beside the agent list.](docs/assets/readme/facade-code-hero.png)

## Facade Framework

**A high-performance agent collaboration framework, built in Rust.** Optimized for running many agents and keeping messages flowing.

Everyday use: **44 MB** peak Framework memory with 10 agents. Stress test: **100+ agents on a single laptop**, stable under sustained messaging load.

Agents can operate other agents just as you do (Agent Use). Start agents, send messages, read screens, type into terminals, and more. Under the hood, CLIs such as Claude Code and Codex run in their own PTYs, with agent and terminal controls exposed through MCP.

Connect your machines into one distributed agent cluster (Agent Mesh). Each machine runs its own Facade Framework, so any node can manage agents across the cluster. Multi-hop routing over SSH connects them, with no central controller.

👉 [Install & Quickstart](https://facadecode.com/docs/install/) · [Performance](https://facadecode.com/docs/performance/)

## Facade Extension

**A minimalist agent panel for your IDE.** The Facade Extension adds the Agent Panel, where you can launch agents and open their terminals alongside your files. It’s powered by Facade Framework, which is installed automatically with the extension.

👉 Install from the [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) or [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## App Integration

**Built to integrate with the apps you already use.** Facade Framework is about **10 MB** to download and easy to integrate with any app that supports MCP. Plan in your desktop app and run the team locally, keep it on a server and direct it from your phone, or run it inside Grok Bot’s cloud computer.

👉 [Integration Guide](https://facadecode.com/docs/integrations/)

## Feedback & Contributions

**Share feedback.** Report bugs and suggest features in [GitHub Issues](https://github.com/y5ez3g/facadecode/issues).

**Contribute.** Help improve the code, documentation, or integrations. Start with the [contributing guide](CONTRIBUTING.md).

## Compatibility

<p>
<strong>Supported CLIs:</strong>
<a href="https://code.claude.com/docs/en/overview"><img src="extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Code</a> ·
<a href="https://github.com/openai/codex"><picture><source media="(prefers-color-scheme: dark)" srcset="extension/media/agents/codex-dark.svg"><img src="extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex</a> ·
<a href="https://antigravity.google/"><img src="extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity&nbsp;CLI</a> ·
<a href="https://dev.meta.ai/docs/muse-code"><img src="extension/media/agents/muse.png" alt="" width="18" height="18">&nbsp;Muse&nbsp;Code</a> ·
<a href="https://opencode.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="extension/media/agents/opencode-dark.svg"><img src="extension/media/agents/opencode-light.svg" alt="" width="18" height="18"></picture>&nbsp;OpenCode</a> ·
<a href="https://pi.dev/"><img src="extension/media/agents/pi.svg" alt="" width="18" height="18">&nbsp;Pi</a> ·
<a href="https://github.com/can1357/oh-my-pi"><img src="extension/media/agents/omp.png" alt="" width="18" height="18">&nbsp;Oh&nbsp;My&nbsp;Pi</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="extension/media/agents/grok-dark.svg"><img src="extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="extension/media/agents/devin-dark.svg"><img src="extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin&nbsp;CLI</a> ·
<a href="https://kiro.dev/docs/cli/"><img src="extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro&nbsp;CLI</a> ·
<a href="https://qoder.com/"><img src="extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder&nbsp;CLI</a> ·
<a href="https://github.com/features/copilot/cli"><picture><source media="(prefers-color-scheme: dark)" srcset="extension/media/agents/copilot-dark.svg"><img src="extension/media/agents/copilot-light.svg" alt="" width="18" height="18"></picture>&nbsp;GitHub&nbsp;Copilot&nbsp;CLI</a>
</p>

<p>
<strong>Tested IDEs:</strong>
<a href="https://code.visualstudio.com/"><img src="docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="extension/media/agents/grok-dark.svg"><img src="extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="extension/media/agents/devin-dark.svg"><img src="extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Tested MCP apps:</strong>
<a href="https://claude.ai/download"><img src="extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="extension/media/agents/codex-dark.svg"><img src="extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="extension/media/agents/grok-dark.svg"><img src="extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code is an independent product and is not affiliated with, endorsed by, or sponsored by the providers of the third-party tools shown. All third-party trademarks and logos belong to their respective owners.</sub>
