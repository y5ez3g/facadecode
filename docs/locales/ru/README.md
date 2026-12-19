<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Высокопроизводительный фреймворк совместной работы агентов с минималистичной панелью агентов для IDE.**

[![Сайт](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/ru/)
[![Установки из VS Code Marketplace](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Загрузки с Open VSX](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · **Русский** · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![Facade Code в VS Code. Вверху списка агентов закреплены Lead и Scout, справа открыт терминал Claude Code.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Высокопроизводительный фреймворк совместной работы агентов, созданный на Rust.** Оптимизирован для запуска многих агентов и бесперебойной доставки сообщений.

Повседневное использование: пиковая память Framework — **44 MB** при 10 агентах. Стресс-тест: **100+ агентов на одном ноутбуке**, стабильная работа при длительной нагрузке сообщениями.

Агенты могут управлять другими агентами так же, как вы (Agent Use). Запускать агентов, отправлять сообщения, читать экраны, вводить текст в терминалы и многое другое. Под капотом CLI, такие как Claude Code и Codex, работают в собственных PTY, а управление агентами и терминалами доступно через MCP.

Объединяйте свои машины в один распределённый кластер агентов (Agent Mesh). Каждая машина запускает собственный Facade Framework, поэтому любой узел может управлять агентами всего кластера. Многошаговая маршрутизация по SSH соединяет их без единого контроллера.

👉 [Установка и быстрый старт](https://facadecode.com/ru/docs/install/) · [Производительность](https://facadecode.com/ru/docs/performance/)

## Facade Extension

**Минималистичная панель агентов для вашей IDE.** Facade Extension добавляет Agent Panel, где вы можете запускать агентов и открывать их терминалы рядом с файлами. Работает на Facade Framework, который устанавливается автоматически вместе с расширением.

👉 Установите из [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) или [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## Интеграция с приложениями

**Создано для интеграции с приложениями, которыми вы уже пользуетесь.** Facade Framework занимает около **10 MB** при скачивании и легко подключается к любому приложению с поддержкой MCP. Планируйте в настольном приложении и запускайте команду локально, держите её на сервере и руководите ею с телефона или запускайте внутри облачного компьютера Grok Bot.

👉 [Руководство по интеграции](https://facadecode.com/ru/docs/integrations/)

## Обратная связь и вклад

**Поделитесь отзывом.** Сообщайте об ошибках и предлагайте функции в [GitHub Issues](https://github.com/y5ez3g/facadecode/issues).

**Вносите вклад.** Помогайте улучшать код, документацию и интеграции. Начните с [руководства по внесению вклада](../../../CONTRIBUTING.md).

## Совместимость

<p>
<strong>Поддерживаемые CLI:</strong>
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
<strong>Проверенные IDE:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Проверенные приложения MCP:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code — независимый продукт; он не связан с поставщиками показанных сторонних инструментов, не одобрен ими и не спонсируется ими. Все сторонние товарные знаки и логотипы принадлежат их соответствующим владельцам.</sub>
