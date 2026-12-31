<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**面向 Agent 协作的高性能框架，搭配适用于 IDE 的极简 Agent 面板。**

[![官网](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/zh-cn/)
[![VS Code Marketplace 安装量](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX 下载量](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![GitHub Releases 下载量](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

[English](../../../README.md) · **简体中文** · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![VS Code 中的 Facade Code。Lead 和 Scout 已固定在 Agent 列表中，列表旁打开了 Claude Code 终端。](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**面向 Agent 协作的高性能框架，使用 Rust 编写。** 经过优化，可同时运行大量 Agent，并保持消息收发顺畅。

日常运行 10 个 Agent 时，Facade Framework 的内存占用峰值为 **44 MB**。在压力测试中，**一台笔记本电脑上运行着 100 多个 Agent**，框架在持续的消息负载下仍能稳定运行。

Agent 可以像你一样操作其他 Agent（Agent Use），例如启动 Agent、发送消息、读取屏幕内容、在终端中输入文字等。Claude Code、Codex 等 CLI 各自在独立的 PTY 中运行，Facade Framework 通过 MCP 提供控制 Agent 和终端的接口。

把你的机器连成一个分布式 Agent 集群（Agent Mesh）。每台机器都运行自己的 Facade Framework 实例，因此任一节点都能管理整个集群中的 Agent。各台机器通过 SSH 多跳路由互联，集群中没有中央控制器。

👉 [安装与快速开始](https://facadecode.com/zh-cn/docs/install/) · [性能](https://facadecode.com/zh-cn/docs/performance/)

## Facade Extension

**为你的 IDE 打造的极简 Agent 面板。** Facade Extension 添加了 Agent Panel，你可以在面板中启动 Agent，并在文件旁打开对应的终端。扩展由 Facade Framework 驱动，后者会随扩展自动安装。

👉 从 [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) 或 [Open VSX](https://open-vsx.org/extension/facade/facadecode) 安装。

## 应用集成

**专为与你正在使用的应用集成而设计。** Facade Framework 的下载大小约为 **10 MB**。你可以轻松地将它集成到任何支持 MCP 的应用中。在桌面应用中制定计划后，你可以让 Agent 团队在本机运行。你也可以让团队在服务器上持续运行，用手机指挥，或让团队在 Grok Bot 的云电脑上运行。

👉 [集成指南](https://facadecode.com/zh-cn/docs/integrations/)

## 反馈与贡献

**分享反馈。** 在 [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) 报告 bug、提出功能建议。

**参与贡献。** 欢迎帮助改进代码、文档或应用集成。可以先阅读[贡献指南](../../../CONTRIBUTING.md)。

## 兼容性

<p>
<strong>支持的 CLI：</strong>
<a href="https://code.claude.com/docs/en/overview"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Code</a> ·
<a href="https://github.com/openai/codex"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity&nbsp;CLI</a> ·
<a href="https://dev.meta.ai/docs/muse-code"><img src="../../../extension/media/agents/muse.png" alt="" width="18" height="18">&nbsp;Muse&nbsp;Code</a> ·
<a href="https://opencode.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/opencode-dark.svg"><img src="../../../extension/media/agents/opencode-light.svg" alt="" width="18" height="18"></picture>&nbsp;OpenCode</a> ·
<a href="https://pi.dev/"><img src="../../../extension/media/agents/pi.svg" alt="" width="18" height="18">&nbsp;Pi</a> ·
<a href="https://github.com/can1357/oh-my-pi"><img src="../../../extension/media/agents/omp.png" alt="" width="18" height="18">&nbsp;Oh&nbsp;My&nbsp;Pi</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin&nbsp;CLI</a> ·
<a href="https://kiro.dev/docs/cli/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro&nbsp;CLI</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder&nbsp;CLI</a> ·
<a href="https://github.com/features/copilot/cli"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/copilot-dark.svg"><img src="../../../extension/media/agents/copilot-light.svg" alt="" width="18" height="18"></picture>&nbsp;GitHub&nbsp;Copilot&nbsp;CLI</a>
</p>

<p>
<strong>已测试的 IDE：</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>已测试的 MCP 应用：</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code 是一款独立产品，与本页所列第三方工具的提供商没有关联，也未获得这些提供商的认可或赞助。所有第三方商标和徽标均归各自所有者所有。</sub>