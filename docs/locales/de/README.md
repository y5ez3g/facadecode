<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Ein leistungsstarkes Framework zur Agentenkollaboration mit einem modernen Agenten-Panel für IDEs.**

[![Website](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/de/)
[![Installationen im VS Code Marketplace](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX-Downloads](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · **Deutsch** · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![Das Agent Panel von Facade Code auf der linken Seite, mit einer Animation von Agenten, die über Rechner hinweg zusammenarbeiten, auf der rechten Seite.](../../../docs/assets/readme/facade-code-hero.gif)

## Facade Framework

**Ein leistungsstarkes Framework zur Agentenkollaboration, gebaut in Rust.** Optimiert für den Betrieb vieler Agenten und einen flüssigen Nachrichtenaustausch.

Alltagsgebrauch: **44 MB** Spitzen-Speichernutzung der Framework mit 10 Agenten. Stresstest: **100+ Agenten auf einem einzelnen Laptop**, stabil unter anhaltender Nachrichtenlast.

Agenten können andere Agenten bedienen, genau wie Sie (Agent Use). Starten Sie Agenten, senden Sie Nachrichten, lesen Sie Bildschirme, tippen Sie in Terminals und mehr. Unter der Haube laufen CLIs wie Claude Code und Codex in ihren eigenen PTYs, deren Steuerung von Agenten und Terminals über MCP verfügbar ist.

Verbinden Sie Ihre Rechner zu einem verteilten Agentencluster (Agent Mesh). Jeder Rechner führt seine eigene Facade Framework aus, sodass jeder Knoten Agenten im gesamten Cluster verwalten kann. Mehrhop-Routing über SSH verbindet sie, ohne zentralen Controller.

👉 [Installieren & Schnellstart](https://facadecode.com/de/docs/install/) · [Leistung](https://facadecode.com/de/docs/performance/)

## Facade Extension

**Ein modernes Agenten-Panel für Ihre IDE.** Die Facade Extension fügt das Agent Panel hinzu, in dem Sie Agenten starten und ihre Terminals neben Ihren Dateien öffnen können. Sie wird von Facade Framework angetrieben, das mit der Erweiterung automatisch installiert wird.

👉 Installieren aus dem [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) oder [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## App-Integration

**Gebaut für die Integration mit den Apps, die Sie bereits verwenden.** Facade Framework ist etwa **10 MB** groß zum Herunterladen und lässt sich leicht in jede App integrieren, die MCP unterstützt. Planen Sie in Ihrer Desktop-App und führen Sie das Team lokal aus, behalten Sie es auf einem Server und steuern Sie es von Ihrem Telefon, oder führen Sie es im Cloud-Computer von Grok Bot aus.

👉 [Integrationsanleitung](https://facadecode.com/de/docs/integrations/)

## Feedback & Beiträge

**Teilen Sie Feedback.** Melden Sie Fehler und schlagen Sie Funktionen in [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) vor.

**Tragen Sie bei.** Helfen Sie, Code, Dokumentation oder Integrationen zu verbessern. Beginnen Sie mit der [Beitragsrichtlinie](../../../CONTRIBUTING.md).

## Kompatibilität

<p>
<strong>Unterstützte CLIs:</strong>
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
<strong>Getestete IDEs:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Getestete MCP-Apps:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code ist ein unabhängiges Produkt und steht in keiner Verbindung zu den Anbietern der dargestellten Drittanbieter-Tools, wird von diesen nicht unterstützt oder gesponsert. Alle Marken und Logos Dritter gehören ihren jeweiligen Eigentümern.</sub>
