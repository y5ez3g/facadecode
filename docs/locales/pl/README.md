<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Wydajny framework współpracy agentów z minimalistycznym panelem agentów dla IDE.**

[![Witryna](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/pl/)
[![Instalacje z VS Code Marketplace](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Pobrania z Open VSX](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · **Polski**

</div>

![Facade Code w VS Code z agentami Lead i Scout przypiętymi u góry listy oraz otwartym obok terminalem Claude Code.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Wydajny framework współpracy agentów, zbudowany w Rust.** Zoptymalizowany pod uruchamianie wielu agentów i sprawny przepływ wiadomości.

Codzienne użycie: szczytowe zużycie pamięci frameworka **44 MB** przy 10 agentach. Test obciążeniowy: **100+ agentów na jednym laptopie**, stabilne przy długotrwałym obciążeniu wiadomościami.

Agenci mogą obsługiwać innych agentów tak jak ty (Agent Use). Uruchamiaj agentów, wysyłaj wiadomości, odczytuj ekrany, wpisuj tekst do terminali i nie tylko. Pod maską CLI, takie jak Claude Code i Codex, działają we własnych PTY, a sterowanie agentami i terminalami jest wystawione przez MCP.

Połącz swoje maszyny w jeden rozproszony klaster agentów (Agent Mesh). Każda maszyna uruchamia własny Facade Framework, więc każdy węzeł może zarządzać agentami w całym klastrze. Routing wielohopowy przez SSH łączy je, bez centralnego kontrolera.

👉 [Instalacja i szybki start](https://facadecode.com/pl/docs/install/) · [Wydajność](https://facadecode.com/pl/docs/performance/)

## Facade Extension

**Minimalistyczny panel agentów dla twojego IDE.** Facade Extension dodaje Agent Panel, w którym możesz uruchamiać agentów i otwierać ich terminale obok swoich plików. Jest napędzane przez Facade Framework, który jest instalowany automatycznie wraz z rozszerzeniem.

👉 Zainstaluj z [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) lub [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## Integracja z aplikacjami

**Zbudowane tak, aby integrować się z aplikacjami, których już używasz.** Facade Framework ma około **10 MB** pobierania i łatwo integruje się z każdą aplikacją obsługującą MCP. Planuj w aplikacji desktopowej i uruchamiaj zespół lokalnie, trzymaj go na serwerze i kieruj nim z telefonu albo uruchom go wewnątrz maszyny w chmurze Grok Bot.

👉 [Przewodnik integracji](https://facadecode.com/pl/docs/integrations/)

## Opinie i wkład

**Podziel się opinią.** Zgłaszaj błędy i proponuj funkcje w [GitHub Issues](https://github.com/y5ez3g/facadecode/issues).

**Wnieś wkład.** Pomóż poprawić kod, dokumentację lub integracje. Zacznij od [przewodnika wnoszenia wkładu](../../../CONTRIBUTING.md).

## Zgodność

<p>
<strong>Obsługiwane CLI:</strong>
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
<strong>Przetestowane IDE:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Przetestowane aplikacje MCP:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code jest niezależnym produktem i nie jest powiązany, wspierany ani sponsorowany przez dostawców prezentowanych narzędzi innych firm. Wszystkie znaki towarowe i logo innych firm należą do ich odpowiednich właścicieli.</sub>
