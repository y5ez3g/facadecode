<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Un framework de alto rendimiento para la colaboración entre agentes, con un panel de agentes minimalista para IDE.**

[![Sitio web](https://img.shields.io/badge/Sitio%20web-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/es/)
[![Instalaciones en VS Code Marketplace](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Descargas en Open VSX](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · **Español** · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![Facade Code en VS Code con Lead y Scout anclados y una terminal de Claude Code junto a la lista de agentes.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Un framework de alto rendimiento para la colaboración entre agentes, escrito en Rust.** Optimizado para ejecutar muchos agentes y mantener los mensajes fluyendo sin interrupciones.

En el día a día: **44 MB** de memoria máxima de Framework con 10 agentes. Prueba de estrés: **más de 100 agentes en una sola computadora portátil**, estable bajo una carga sostenida de mensajes.

Los agentes pueden operar a otros agentes igual que usted (Agent Use): iniciar agentes, enviar mensajes, leer pantallas, escribir en terminales y mucho más. Internamente, las CLI como Claude Code y Codex se ejecutan cada una en su propio PTY, y los controles de agentes y terminales se exponen mediante MCP.

Conecte sus máquinas en un solo clúster de agentes distribuido (Agent Mesh). Cada máquina ejecuta su propia instancia de Facade Framework, así que cualquier nodo puede administrar agentes en todo el clúster. Las máquinas se conectan mediante enrutamiento multisalto por SSH, sin un controlador central.

👉 [Instalar y empezar](https://facadecode.com/es/docs/install/) · [Rendimiento](https://facadecode.com/es/docs/performance/)

## Facade Extension

**Un panel de agentes minimalista para su IDE.** La Facade Extension añade el Agent Panel, donde puede lanzar agentes y abrir sus terminales junto a sus archivos. Se basa en Facade Framework, que se instala automáticamente con la extensión.

👉 Instálela desde [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) u [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## Integración de aplicaciones

**Diseñado para integrarse con las aplicaciones que ya usa.** Facade Framework ocupa unos **10 MB** de descarga y se integra fácilmente con cualquier aplicación compatible con MCP. Planifique en su aplicación de escritorio y ejecute el equipo localmente, déjelo funcionando en un servidor y diríjalo desde su teléfono, o ejecútelo dentro de la computadora en la nube de Grok Bot.

👉 [Guía de integración](https://facadecode.com/es/docs/integrations/)

## Comentarios y contribuciones

**Comparta sus comentarios.** Reporte errores y sugiera funcionalidades en [GitHub Issues](https://github.com/y5ez3g/facadecode/issues).

**Contribuya.** Ayude a mejorar el código, la documentación o las integraciones. Empiece con la [guía de contribución](../../../CONTRIBUTING.md).

## Compatibilidad

<p>
<strong>CLI compatibles:</strong>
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
<strong>IDE probados:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Aplicaciones MCP probadas:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code es un producto independiente y no está afiliado, respaldado ni patrocinado por los proveedores de las herramientas de terceros mostradas. Todas las marcas comerciales y logotipos de terceros pertenecen a sus respectivos propietarios.</sub>
