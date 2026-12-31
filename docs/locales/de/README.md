<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Ein leistungsstarkes Framework für die Zusammenarbeit von Agenten, mit einem minimalistischen Agenten-Panel für IDEs.**

[![Website](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/de/)
[![Installationen im VS Code Marketplace](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX-Downloads](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![GitHub Releases-Downloads](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · **Deutsch** · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![Facade Code in VS Code. Lead und Scout sind angeheftet. Neben der Agentenliste ist ein Terminal von Claude Code geöffnet.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Ein leistungsstarkes Framework für die Zusammenarbeit von Agenten, geschrieben in Rust.** Optimiert für den Betrieb vieler Agenten und einen flüssigen Nachrichtenaustausch.

Im Alltag: **44 MB** maximaler Speicherverbrauch des Frameworks bei 10 Agenten. Stresstest: **100+ Agenten auf einem einzigen Laptop**, stabil auch unter anhaltender Nachrichtenlast.

Agenten können andere Agenten genauso steuern wie Sie (Agent Use) und dabei zum Beispiel Agenten starten, Nachrichten senden, Bildschirminhalte auslesen und Text in Terminals eingeben. Intern laufen CLIs wie Claude Code und Codex jeweils in einem eigenen PTY. Über MCP lassen sich Agenten und Terminals steuern.

Verbinden Sie Ihre Maschinen zu einem verteilten Agentencluster (Agent Mesh). Auf jeder Maschine läuft eine eigene Instanz von Facade Framework. So kann jeder Knoten Agenten im gesamten Cluster verwalten. Multi-Hop-Routing über SSH verbindet die Maschinen ohne zentralen Controller.

👉 [Installation & Schnellstart](https://facadecode.com/de/docs/install/) · [Leistung](https://facadecode.com/de/docs/performance/)

## Facade Extension

**Ein minimalistisches Agenten-Panel für Ihre IDE.** Die Facade Extension fügt das Agent Panel hinzu, in dem Sie Agenten starten und ihre Terminals neben Ihren Dateien öffnen können. Sie basiert auf Facade Framework, das automatisch mit der Erweiterung installiert wird.

👉 Installieren Sie die Erweiterung über den [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) oder über [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## App-Integration

**Für die Integration in die Apps entwickelt, die Sie bereits nutzen.** Der Download von Facade Framework ist etwa **10 MB** groß. Das Framework lässt sich leicht in jede App integrieren, die MCP unterstützt. Planen Sie in Ihrer Desktop-App und lassen Sie das Team lokal arbeiten. Sie können das Team auch auf einem Server betreiben und vom Smartphone aus steuern oder es auf dem Cloud-Computer von Grok Bot laufen lassen.

👉 [Integrationsanleitung](https://facadecode.com/de/docs/integrations/)

## Feedback & Beiträge

**Feedback geben.** Melden Sie Fehler und schlagen Sie Funktionen in [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) vor.

**Mitwirken.** Helfen Sie, Code, Dokumentation oder Integrationen zu verbessern. Am besten beginnen Sie mit dem [Leitfaden für Beiträge](../../../CONTRIBUTING.md).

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

<sub>Facade Code ist ein unabhängiges Produkt. Es steht in keiner Verbindung zu den Anbietern der hier gezeigten externen Tools und wird von ihnen weder empfohlen noch gesponsert. Alle Marken und Logos Dritter gehören ihren jeweiligen Eigentümern.</sub>
