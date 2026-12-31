<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Um framework de alto desempenho para colaboração entre agentes, com um painel de agentes minimalista para IDEs.**

[![Website](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/pt-br/)
[![Instalações no VS Code Marketplace](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Downloads no Open VSX](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Downloads no GitHub Releases](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · **Português (Brasil)** · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![Facade Code no VS Code com Lead e Scout fixados no topo da lista de agentes e um terminal do Claude Code aberto ao lado.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Um framework de alto desempenho para colaboração entre agentes, feito em Rust.** Otimizado para executar muitos agentes e manter as mensagens fluindo.

No uso diário com 10 agentes, o pico de uso de memória do Facade Framework é de **44 MB**. No teste de estresse com **mais de 100 agentes em um único notebook**, o framework se manteve estável sob carga contínua de mensagens.

Os agentes podem controlar outros agentes da mesma forma que você (Agent Use). Por exemplo, podem iniciar agentes, enviar mensagens, ler o conteúdo das telas e digitar nos terminais. Internamente, CLIs como Claude Code e Codex rodam cada uma em seu próprio PTY. O MCP dá acesso aos controles dos agentes e dos terminais.

Conecte suas máquinas em um único cluster de agentes distribuído (Agent Mesh). Cada máquina executa seu próprio Facade Framework, então qualquer nó pode gerenciar agentes em todo o cluster. As máquinas se conectam por roteamento multi-hop via SSH, sem controlador central.

👉 [Instalação e início rápido](https://facadecode.com/pt-br/docs/install/) · [Desempenho](https://facadecode.com/pt-br/docs/performance/)

## Facade Extension

**Um painel de agentes minimalista para a sua IDE.** A Facade Extension adiciona o Agent Panel, onde você pode iniciar agentes e abrir os terminais deles ao lado dos seus arquivos. A extensão funciona com base no Facade Framework, que é instalado automaticamente junto com ela.

👉 Instale do [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) ou do [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## Integração com aplicativos

**Feito para se integrar aos aplicativos que você já usa.** O download do Facade Framework tem cerca de **10 MB**. O framework se integra facilmente a qualquer aplicativo com suporte a MCP. Você pode planejar o trabalho no aplicativo para desktop e executar a equipe de agentes localmente, mantê-la em execução em um servidor e comandá-la pelo celular ou executá-la no computador em nuvem do Grok Bot.

👉 [Guia de integração](https://facadecode.com/pt-br/docs/integrations/)

## Feedback e contribuições

**Compartilhe feedback.** Reporte bugs e sugira funcionalidades no [GitHub Issues](https://github.com/y5ez3g/facadecode/issues).

**Contribua.** Ajude a melhorar o código, a documentação ou as integrações. Comece pelo [guia de contribuição](../../../CONTRIBUTING.md).

## Compatibilidade

<p>
<strong>CLIs compatíveis:</strong>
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
<strong>IDEs testadas:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Aplicativos MCP testados:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>O Facade Code é um produto independente. Não tem vínculo com os fornecedores das ferramentas de terceiros apresentadas nem recebe endosso ou patrocínio deles. Todas as marcas e todos os logotipos de terceiros pertencem aos respectivos proprietários.</sub>
