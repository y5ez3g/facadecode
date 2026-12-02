<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**VS Code için çoklu aracı orkestratörü.**

Aracıların kendi CLI'larını çalıştırın, kod düzenleyin ve değişiklikleri aynı IDE penceresinde inceleyin. Kendi hesaplarınızı ve aboneliklerinizi kullanın, aracıların pencereler ve makineler arasında iş birliği yapmasını sağlayın.

[![Web Sitesi: facadecode.com](https://img.shields.io/badge/Web%20Sitesi-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: yükle](https://img.shields.io/badge/VS%20Code%20Marketplace-y%C3%BCkle-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: yükle](https://img.shields.io/badge/Open%20VSX-y%C3%BCkle-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Sürümler: IDE'yi indir](https://img.shields.io/badge/S%C3%BCr%C3%BCmler-IDE'yi%20indir-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Sorunlar: hata bildir](https://img.shields.io/badge/Sorunlar-hata%20bildir-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · **Türkçe** · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![facadecode.com adresinde 2 dakikalık demoyu izleyin](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## Kurulum

```sh
code --install-extension facade.facadecode
```

**Facade Code**'u [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) veya [Open VSX](https://open-vsx.org/extension/facade/facadecode) üzerinden de yükleyebilirsiniz. VS Code'un masaüstü sürümünü kullanın. macOS, Linux ve Windows için x64 ve arm64 paketleri sunulur.

Uzantı Facade Framework'ü içerir. Kullanacağınız CLI'yı aracının çalışacağı makineye yükleyin ve gerekiyorsa o makinede oturum açın. [Desteklenen CLI türlerine](../../../extension/README.md#supported-agent-clis) bakın.

> **CLI izin verdiğinde aracılar varsayılan olarak onay istemi olmadan çalışır.** CLI'nın kendi onay istemlerini ve korumalı alanını kullanmak için aracının çalıştığı makinede `yolo` ayarını kapatın. Her başlatma ve devam ettirme işlemi geçerli ayarı okur. [Uzantıyı yükleme](../../../extension/README.md#install) bölümüne bakın.

## Agent Panel

**Kodunuz ve aracılarınız aynı pencerede.**

Facade Code her aracının CLI'sını dosyalarınızın yanında bir terminal sekmesinde çalıştırır. Aracı CLI'nın kendi araçlarını ve hesabını kullanır. Panel, Facade Code'un yönettiği ve geçerli filtreye uyan çalışan aracıları gösterir.

- **Terminali aracı kartından açın.** Terminal sekmesini kapattığınızda aracı çalışmaya devam eder. Pin uygulanmış bir sekmeyi kapatmak aracının o çalışma alanındaki Pin'ini de kaldırır. Terminali yeniden açmak için kartı seçin.
- **Aracı durumunu izleyin.** Kartlar etkinliği, müdahale gerektiren durumları, hataları veya son girdiyi gösterir. Ayrıntılarda oturum adı veya terminal başlığı, aracı başvurusu, başlangıç zamanı ve konum yer alır. Pencere yeniden yüklendiğinde aracılar çalışmaya devam eder.
- **Klasör veya çalışma ağacı seçin.** Aracıyı seçtiğiniz klasörde çalıştırın veya değişiklikleri ayrı tutmak için bir Git çalışma ağacı oluşturun. Çalışma alanını yeniden açtığınızda terminali yeniden açmak veya oturumu geri yüklemeyi denemek için **Pin** kullanın. Kayıtlı oturumu olmayan bir Pin, geçerli CLI girdisiyle yeni bir aracı başlatabilir. Kayıtlı bir oturuma devam etmek için **Resume Agent...** komutunu seçin. [Pin ve Resume davranışına](../../../extension/GUIDE.md#resume-and-pin) bakın.

## Agent Use

**Görevleri devredin ve aracıların birlikte çalışmasını sağlayın.**

Desteklenen bir CLI Facade'ın MCP araçlarına bağlandığında, aracı yeni aracılar başlatabilir. Erişim sınırları içinde diğer aracıları bulabilir, durdurabilir, onlarla mesaj alışverişi yapabilir, terminali okuyabilir, metin yazabilir ve tuşlara basabilir.

- **Aracı başlatın.** Bir aracıdan başka bir aracı için yapılandırılmış bir CLI, erişilebilir bir makine ve bir klasör veya yeni çalışma ağacı seçmesini ve ilk görevi vermesini isteyin.
- **Mesaj gönderin.** Facade Code mesajın tamamını tek seferde yapıştırır. Gönderilmemiş metin veya yanıt bekleyen bir istem varsa giriş alanının boşalmasını bekler. Mesajı gönderemezse hatayı bildirir. Terminalde `facade send` ile mesaj gönderebilir ve gerekirse o mesaja verilen yanıtı bekleyebilirsiniz.
- **Bekleyen aracıya yardımcı olun.** Terminali okuyabilir veya bir yanıt yazabilirsiniz. Alt aracı tanınan bir girdi türünü 30 saniye beklerse ya da 30 saniye hata durumunda kalırsa, Facade Code onu başlatan aracıya bildirim gönderir.

## Agent Mesh

**Pencereler ve makineler arasında iş birliği yapın.**

Aynı Facade dizinini kullanan pencereler, Framework'teki aynı aracı kayıtlarını okur. Başka bir makinedeki aracılarla çalışmak için **Makineleri Yönet...** ile o makineye bağlanın.

- **Birden çok pencerede çalışın.** Varsayılan **Otomatik** filtresi geçerli çalışma alanıyla ilişkili aracıları gösterir. **Tümü**, erişilebilen makinelerde Facade Code'un yönettiği çalışan aracıları gösterir. `yolo` açıkken aracı, Framework'ünün erişebildiği tüm aracılar üzerinde işlem yapabilir. Kapalıyken yalnızca kendi oluşturma ağacındaki aracılara erişebilir.
- **Uzak çalışma alanı kullanın.** [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh) penceresinde çalışma alanı uzantısı SSH ana bilgisayarında çalışır ve onun dosyalarını, araçlarını ve hesaplarını kullanır. Başka bir makineye erişmek için çalışma alanının ana bilgisayarından Facade bağlantısı kurun. Hedef makine, Facade Framework'ü ve seçilen CLI'yı VS Code olmadan çalıştırabilir. [Makineye bağlanma](../../../extension/GUIDE.md#machines-and-remote-windows) adımlarına bakın.
- **Telefonunuzdan koordine edin.** [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control) kullanarak Claude mobil uygulamasını bilgisayarınızdaki bir Claude Code oturumuna bağlayın. Bu oturum diğer aracıları Facade Code üzerinden koordine edebilir ve ilerlemeyi telefonunuza bildirebilir.

<sub>Remote Control desteklenen bir Claude Code sürümü, uygun bir abonelik ve tam kapsamlı oturum açma gerektirir. [Kurulum gereksinimlerine](https://code.claude.com/docs/en/remote-control#requirements) bakın.</sub>

## Facade Code IDE (Preview)

**Birden çok proje. Tek pencere.**

Projeleri, özellik çalışma ağaçlarını ve aracı ekiplerini özel bir çalışma alanı çubuğunda düzenleyin. Aracılar arka planda çalışmaya devam ederken ilgili dosyaları ve terminalleriyle projeler arasında geçiş yapın.

IDE önizlemesini indirin: [macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [Tüm sürümler](https://github.com/y5ez3g/facadecode/releases)

IDE, mevcut düzenleyicinizin yanına yüklenen ve onunla hiçbir şey paylaşmayan bir VS Code çatalıdır (fork): ayarlar, uzantılar ve `facade` komutu tamamen ayrıdır. Uzantıları [Open VSX](https://open-vsx.org) üzerinden gelir; Remote Development ve C/C++ gibi birkaç tescilli Microsoft uzantısı yalnızca resmi Microsoft derlemelerinde çalışır. Mimari ve spesifikasyonlar [`docs/ide/`](../../ide/) altındadır.

## Kaynaktan Derleme

- **Uzantı:** Paketi derlemesi için kodlama aracınıza [`extension/AGENTS.md`](../../../extension/AGENTS.md) dosyasını verin.
- **IDE:** Uygulamayı derlemesi için kodlama aracınıza [`docs/ide/RELEASE.md`](../../ide/release.md) dosyasını verin.

Katkıda bulunma yönergeleri ve dal disiplini için [`CONTRIBUTING.md`](CONTRIBUTING.md) ve [`docs/ide/ENGINEERING.md`](../../ide/engineering.md) dosyalarına bakın.

## Geri Bildirim

- **Hatalar ve fikirler:** [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) veya IDE içinde **Yardım > Sorun Bildir**.
- **Güvenlik açıkları:** Lütfen [`SECURITY.md`](SECURITY.md) dosyasına göre gizli olarak bildirin.

## Lisans

MIT lisansı. [`LICENSE.txt`](../../../LICENSE.txt) dosyasına bakın. IDE, VS Code'un bir fork'udur ve VS Code'un MIT bildirimini [`ide/LICENSE.txt`](../../../ide/LICENSE.txt) dosyasında korur.

<sub>Facade Code bağımsız bir üründür ve gösterilen üçüncü taraf araçların sağlayıcılarına bağlı değildir, onlar tarafından onaylanmamıştır veya desteklenmemektedir. Tüm üçüncü taraf ticari markaları ve logoları ilgili sahiplerine aittir.</sub>
