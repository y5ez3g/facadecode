<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**IDE 向けのミニマルなエージェントパネルを備えた、高性能なエージェント連携フレームワークです。**

[![ウェブサイト](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/ja/)
[![VS Code Marketplace のインストール数](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX のダウンロード数](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![GitHub Releases のダウンロード数](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · **日本語** · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![VS Code で開いた Facade Code。エージェント一覧の上部に Lead と Scout がピン留めされ、右側に Claude Code のターミナルが開いています。](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Rust で構築された、高性能なエージェント連携フレームワークです。** 多数のエージェントを同時に動かし、メッセージを滞りなくやり取りできるよう最適化されています。

日常的な利用では、エージェントを 10 個実行した場合の Facade Framework のメモリ使用量は最大 **44 MB** です。ストレステストでは、メッセージの送受信による負荷が続く中でも、**1 台のノートパソコンで 100 個以上のエージェント**を安定して実行できました。

エージェントは、あなたと同じように他のエージェントを操作できます（Agent Use）。エージェントの起動、メッセージの送信、画面の読み取り、ターミナルへの入力などが可能です。内部では、Claude Code や Codex などの CLI がそれぞれ専用の PTY で動作します。MCP 経由でエージェントとターミナルを操作できます。

複数のマシンをつなげて、1 つの分散型エージェントクラスターを構成できます（Agent Mesh）。各マシンがそれぞれ Facade Framework を実行するため、どのノードからでもクラスター全体のエージェントを管理できます。マシン同士は SSH 経由のマルチホップルーティングで接続され、中央コントローラーはありません。

👉 [インストールとクイックスタート](https://facadecode.com/ja/docs/install/) · [パフォーマンス](https://facadecode.com/ja/docs/performance/)

## Facade Extension

**IDE 向けのミニマルなエージェントパネルです。** Facade Extension は Agent Panel を追加します。ここからエージェントを起動し、ファイルの横でそのターミナルを開けます。動作の基盤は Facade Framework で、拡張機能と一緒に自動でインストールされます。

👉 [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) または [Open VSX](https://open-vsx.org/extension/facade/facadecode) からインストールしてください。

## アプリ連携

**すでにお使いのアプリと連携できるよう設計されています。** Facade Framework のダウンロードサイズは約 **10 MB** です。MCP に対応しているアプリなら、どれとでも簡単に連携できます。デスクトップアプリで計画を立ててエージェントのチームをローカルで動かす、サーバーで動かし続けてスマートフォンから指示を出す、Grok Bot のクラウドコンピューター上で動かす、といった使い方ができます。

👉 [連携ガイド](https://facadecode.com/ja/docs/integrations/)

## フィードバックとコントリビューション

**フィードバックをお寄せください。** バグの報告や機能の提案は [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) で受け付けています。

**プロジェクトにご参加ください。** コード、ドキュメント、連携機能の改善にご協力ください。まずは [コントリビューションガイド](../../../CONTRIBUTING.md) をご覧ください。

## 互換性

<p>
<strong>対応 CLI:</strong>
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
<strong>動作確認済み IDE:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>動作確認済み MCP アプリ:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code は独立した製品です。表示されているサードパーティツールの提供元とは提携関係になく、推奨や後援も受けていません。すべてのサードパーティの商標およびロゴは、それぞれの所有者に帰属します。</sub>
