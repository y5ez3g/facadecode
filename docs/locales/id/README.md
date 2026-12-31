<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Framework berperforma tinggi untuk kolaborasi agen, dengan panel agen minimalis untuk IDE.**

[![Situs web](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/id/)
[![Jumlah instalasi di VS Code Marketplace](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Jumlah unduhan di Open VSX](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Jumlah unduhan di GitHub Releases](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · **Bahasa Indonesia** · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![Facade Code di VS Code dengan Lead dan Scout disematkan di bagian atas daftar agen dan terminal Claude Code terbuka di sebelahnya.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Framework berperforma tinggi untuk kolaborasi agen, dibangun dengan Rust.** Dioptimalkan untuk menjalankan banyak agen dan menjaga kelancaran pertukaran pesan.

Saat menjalankan 10 agen dalam penggunaan sehari-hari, Facade Framework menggunakan memori hingga **44 MB**. Dalam uji stres, Facade Framework tetap stabil saat menjalankan **100+ agen di satu laptop** dengan beban pengiriman pesan yang berkelanjutan.

Agen dapat mengoperasikan agen lain sama seperti Anda (Agent Use): memulai agen, mengirim pesan, membaca layar, mengetik di terminal, dan banyak lagi. Di balik layar, CLI seperti Claude Code dan Codex berjalan di PTY masing-masing, sementara kontrol agen dan terminal disediakan melalui MCP.

Hubungkan mesin-mesin Anda menjadi satu klaster agen terdistribusi (Agent Mesh). Setiap mesin menjalankan instans Facade Framework sendiri sehingga node mana pun dapat mengelola agen di seluruh klaster. Perutean multi-hop melalui SSH menghubungkan mesin-mesin tersebut tanpa pengontrol pusat.

👉 [Pasang & Mulai Cepat](https://facadecode.com/id/docs/install/) · [Performa](https://facadecode.com/id/docs/performance/)

## Facade Extension

**Panel agen minimalis untuk IDE Anda.** Facade Extension menambahkan Agent Panel, tempat Anda dapat meluncurkan agen dan membuka terminalnya di samping berkas Anda. Ekstensi ini berjalan di atas Facade Framework, yang terpasang otomatis bersama ekstensi.

👉 Pasang dari [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) atau [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## Integrasi Aplikasi

**Dirancang untuk terintegrasi dengan aplikasi yang sudah Anda gunakan.** Ukuran unduhan Facade Framework sekitar **10 MB**. Framework ini mudah diintegrasikan dengan aplikasi apa pun yang mendukung MCP. Anda dapat membuat rencana di aplikasi desktop dan menjalankan tim agen secara lokal, membiarkan tim berjalan di server dan mengendalikannya dari ponsel, atau menjalankannya di komputer cloud Grok Bot.

👉 [Panduan Integrasi](https://facadecode.com/id/docs/integrations/)

## Masukan & Kontribusi

**Bagikan masukan.** Laporkan bug dan sarankan fitur di [GitHub Issues](https://github.com/y5ez3g/facadecode/issues).

**Berkontribusi.** Bantu meningkatkan kode, dokumentasi, atau integrasi. Mulailah dengan [panduan kontribusi](../../../CONTRIBUTING.md).

## Kompatibilitas

<p>
<strong>CLI yang didukung:</strong>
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
<strong>IDE yang telah diuji:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Aplikasi MCP yang telah diuji:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code adalah produk independen yang tidak berafiliasi dengan penyedia alat pihak ketiga yang ditampilkan di sini. Para penyedia tersebut tidak memberikan dukungan resmi ataupun sponsor kepada Facade Code. Semua merek dagang dan logo pihak ketiga dimiliki oleh pemegang hak masing-masing.</sub>
