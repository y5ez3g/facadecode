<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Aracıların iş birliği yapmasını sağlayan, IDE'ler için minimalist bir aracı paneline sahip yüksek performanslı bir çerçeve.**

[![Web Sitesi](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/tr/)
[![VS Code Marketplace yükleme sayısı](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX indirmeleri](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![GitHub Releases indirmeleri](https://img.shields.io/github/downloads/y5ez3g/facadecode/total?label=GitHub%20Releases&labelColor=555555&color=1A7F37&style=flat)](https://github.com/y5ez3g/facadecode/releases)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · **Türkçe** · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![VS Code’daki Facade Code panelinde Lead ve Scout aracı listesinde sabitlenmiş. Listenin yanında Claude Code terminali açık.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Aracılar arasında iş birliği sağlamak için Rust ile geliştirilmiş yüksek performanslı bir çerçeve.** Çok sayıda aracıyı çalıştırmak ve mesaj akışını sürdürmek için optimize edilmiştir.

Günlük kullanım: 10 aracıyla Framework'ün en yüksek bellek kullanımı **44 MB**. Stres testi: **tek bir dizüstü bilgisayarda 100+ aracı**, sürekli mesajlaşma yükü altında kararlı çalışır.

Aracılar diğer aracıları tıpkı sizin gibi kullanabilir (Agent Use): aracı başlatabilir, mesaj gönderebilir, ekranları okuyabilir, terminallere yazabilir ve daha fazlasını yapabilirler. Arka planda Claude Code ve Codex gibi CLI'lar kendi PTY'lerinde çalışır; aracı ve terminal denetimleri MCP üzerinden sunulur.

Makinelerinizi tek bir dağıtık aracı kümesinde birleştirin (Agent Mesh). Her makine kendi Facade Framework örneğini çalıştırır. Böylece her düğüm küme genelindeki aracıları yönetebilir. Makineler SSH üzerinden çok atlamalı yönlendirmeyle birbirine bağlanır. Merkezi bir denetleyici yoktur.

👉 [Yükleme ve Hızlı Başlangıç](https://facadecode.com/tr/docs/install/) · [Performans](https://facadecode.com/tr/docs/performance/)

## Facade Extension

**IDE'niz için minimalist bir aracı paneli.** Facade Extension, Agent Panel'i ekler; burada aracıları başlatabilir ve terminallerini dosyalarınızın yanında açabilirsiniz. Uzantı, kendisiyle birlikte otomatik olarak yüklenen Facade Framework üzerinde çalışır.

👉 [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) veya [Open VSX](https://open-vsx.org/extension/facade/facadecode) üzerinden yükleyin.

## Uygulama Entegrasyonu

**Zaten kullandığınız uygulamalarla entegre olacak şekilde tasarlandı.** Facade Framework'ün indirme boyutu yaklaşık **10 MB**. Facade Framework, MCP'yi destekleyen her uygulamayla kolayca entegre edilebilir. Planınızı masaüstü uygulamanızda yapıp ekibi yerelde çalıştırabilir, ekibi bir sunucuda tutup telefonunuzdan yönetebilir veya Grok Bot'un bulut bilgisayarında çalıştırabilirsiniz.

👉 [Entegrasyon Kılavuzu](https://facadecode.com/tr/docs/integrations/)

## Geri Bildirim ve Katkılar

**Geri bildiriminizi paylaşın.** [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) üzerinden hataları bildirin ve özellik önerilerinde bulunun.

**Katkıda bulunun.** Kodu, belgeleri veya entegrasyonları iyileştirmeye yardım edin. [Katkıda bulunma kılavuzu](../../../CONTRIBUTING.md) ile başlayın.

## Uyumluluk

<p>
<strong>Desteklenen CLI'lar:</strong>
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
<strong>Test Edilen IDE'ler:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Test Edilen MCP Uygulamaları:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code bağımsız bir üründür. Burada gösterilen üçüncü taraf araçların sağlayıcılarıyla bağlantısı yoktur ve bu sağlayıcılardan onay veya sponsorluk almamıştır. Üçüncü tarafların tüm ticari markaları ve logoları ilgili sahiplerine aittir.</sub>
