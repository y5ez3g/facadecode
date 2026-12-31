<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Un framework haute performance pour la collaboration entre agents, avec un panneau d’agents minimaliste pour les IDE.**

[![Site web](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/fr/)
[![Installations sur VS Code Marketplace](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Téléchargements sur Open VSX](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Téléchargements sur GitHub Releases](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · **Français** · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![Facade Code dans VS Code avec Lead et Scout épinglés et un terminal Claude Code à côté de la liste des agents.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Un framework haute performance pour la collaboration entre agents, écrit en Rust.** Optimisé pour faire tourner de nombreux agents et faire circuler les messages sans accroc.

Au quotidien, avec 10 agents, la consommation de mémoire de Facade Framework atteint au maximum **44 Mo**. Lors du test de stress, le framework est resté stable avec **plus de 100 agents sur un seul ordinateur portable**, malgré un flux soutenu de messages.

Les agents peuvent piloter d’autres agents exactement comme vous (Agent Use). Ils peuvent notamment démarrer des agents, envoyer des messages, lire le contenu des écrans et saisir du texte dans les terminaux. En interne, les CLI comme Claude Code et Codex s’exécutent chacune dans son propre PTY. Les commandes qui permettent de piloter les agents et les terminaux sont accessibles via MCP.

Reliez vos machines en un seul cluster d’agents distribué (Agent Mesh). Chaque machine exécute sa propre instance de Facade Framework, si bien que n’importe quel nœud peut gérer les agents de tout le cluster. Les machines sont reliées par un routage multi-sauts via SSH, sans contrôleur central.

👉 [Installation et démarrage rapide](https://facadecode.com/fr/docs/install/) · [Performances](https://facadecode.com/fr/docs/performance/)

## Facade Extension

**Un panneau d’agents minimaliste pour votre IDE.** Facade Extension ajoute l’Agent Panel, où vous pouvez lancer des agents et ouvrir leurs terminaux à côté de vos fichiers. Elle repose sur Facade Framework, installé automatiquement avec l’extension.

👉 Installez-la depuis le [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) ou [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## Intégration aux applications

**Conçu pour s’intégrer aux applications que vous utilisez déjà.** Le téléchargement de Facade Framework représente environ **10 Mo**. Le framework s’intègre facilement à toute application compatible avec MCP. Vous pouvez planifier le travail dans votre application de bureau et faire tourner l’équipe d’agents en local, l’héberger sur un serveur et la piloter depuis votre téléphone ou la faire tourner sur l’ordinateur cloud de Grok Bot.

👉 [Guide d’intégration](https://facadecode.com/fr/docs/integrations/)

## Retours et contributions

**Partagez vos retours.** Signalez des bugs et suggérez des fonctionnalités dans [GitHub Issues](https://github.com/y5ez3g/facadecode/issues).

**Contribuez.** Aidez à améliorer le code, la documentation ou les intégrations. Commencez par le [guide de contribution](../../../CONTRIBUTING.md).

## Compatibilité

<p>
<strong>CLI prises en charge&nbsp;:</strong>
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
<strong>IDE testés&nbsp;:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Applications MCP testées&nbsp;:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code est un produit indépendant. Il n’est affilié à aucun des fournisseurs des outils tiers présentés et ne bénéficie ni de leur aval ni de leur parrainage. Toutes les marques et tous les logos de tiers appartiennent à leurs propriétaires respectifs.</sub>
