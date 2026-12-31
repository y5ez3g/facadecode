<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**用於 Agent 協作的高效能框架，搭配專為 IDE 打造的極簡 Agent 面板。**

[![官網](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/zh-tw/)
[![VS Code Marketplace 安裝次數](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX 下載次數](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![GitHub Releases 下載次數](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · **繁體中文** · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![VS Code 中的 Facade Code。Lead 和 Scout 已釘選在 Agent 清單中，清單旁開啟了 Claude Code 終端機。](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**用於 Agent 協作的高效能框架，以 Rust 撰寫。** 經過最佳化，可同時執行大量 Agent，並讓訊息傳遞順暢。

平時執行 10 個 Agent 時，Facade Framework 的記憶體用量最高為 **44 MB**。在壓力測試中，**單台筆電同時執行 100 多個 Agent**，框架在持續的訊息負載下仍能穩定運作。

Agent 可以像你一樣操作其他 Agent（Agent Use），例如啟動 Agent、傳送訊息、讀取畫面、在終端機中輸入文字等。Claude Code、Codex 等 CLI 各自在獨立的 PTY 中執行，Facade Framework 則透過 MCP 提供控制 Agent 和終端機的功能。

將你的機器串連成一個分散式 Agent 叢集（Agent Mesh）。每台機器各自執行 Facade Framework，因此任何節點都能管理整個叢集中的 Agent。各台機器透過 SSH 以多跳路由互連，叢集中沒有中央控制器。

👉 [安裝與快速入門](https://facadecode.com/zh-tw/docs/install/) · [效能](https://facadecode.com/zh-tw/docs/performance/)

## Facade Extension

**為你的 IDE 打造的極簡 Agent 面板。** Facade Extension 會新增 Agent Panel，讓你在面板中啟動 Agent，並在檔案旁開啟對應的終端機。這個延伸模組由 Facade Framework 驅動，後者會隨延伸模組自動安裝。

👉 從 [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) 或 [Open VSX](https://open-vsx.org/extension/facade/facadecode) 安裝。

## 應用程式整合

**專為與你正在使用的應用程式整合而設計。** Facade Framework 的下載大小約為 **10 MB**。你可以輕鬆將它整合到任何支援 MCP 的應用程式中。在桌面應用程式中擬定計畫後，你可以讓 Agent 團隊在本機執行。你也可以讓團隊在伺服器上持續運作，透過手機下達指令，或讓團隊在 Grok Bot 的雲端電腦上執行。

👉 [整合指南](https://facadecode.com/zh-tw/docs/integrations/)

## 意見回饋與貢獻

**提供意見回饋。** 在 [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) 回報錯誤或提出功能建議。

**參與貢獻。** 協助改善程式碼、文件或整合功能。請先閱讀[貢獻指南](../../../CONTRIBUTING.md)。

## 相容性

<p>
<strong>支援的 CLI：</strong>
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
<strong>已測試的 IDE：</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>已測試的 MCP 應用程式：</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code 是獨立產品，與本頁所列第三方工具的供應商沒有關聯，也未獲這些供應商背書或贊助。所有第三方商標與標誌均歸各自的權利人所有。</sub>