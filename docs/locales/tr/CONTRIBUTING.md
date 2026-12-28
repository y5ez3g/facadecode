# Facade Code'a Katkıda Bulunmak

> Bu, [CONTRIBUTING.md](../../../CONTRIBUTING.md) dosyasının çevirisidir. İkisi arasında fark olduğunda İngilizce dosya geçerlidir.

Facade Code, Claude Code ve Codex gibi aracı CLI’larını kodunuzun yanında çalıştırır ve aracıların pencereler ve makineler arasında birlikte çalışmasını sağlar. İki ürünümüzü [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) adresinde herkese açık olarak geliştiriyoruz.

| Ürün | Nedir | Kod |
| --- | --- | --- |
| Facade Framework | Aracı CLI'larını makinelerinizde çalıştırır: insanlar ve betikler için `facade`, aracılar ve uygulamalar için `facade-mcp` | `framework/`, Rust dilinde |
| Facade Extension | Bu aracıları VS Code'a getirir: bir aracı paneli ve aracıların terminalleri | `extension/vscode/`, TypeScript dilinde |

Bu kılavuz, bir hatayı nasıl bildireceğinizi veya bir fikri nasıl önereceğinizi, her ürünü nasıl derleyip test edeceğinizi ve bir değişikliğin `main` dalına nasıl ulaştığını anlatır. Güvenlik açıklarını [SECURITY.md](SECURITY.md) dosyasında anlatıldığı gibi gizli olarak bildirin. Kodlama aracıları [AGENTS.md](../../../AGENTS.md) dosyasına da uyar.

## Hatalar ve fikirler

Issue'lar hatalar ve fikirler içindir. Facade Code'un nasıl çalıştığını öğrenmek için [README](README.md) dosyasını ve [belgeleri](../../README.md) okuyun; bunlardaki bir yanlış da diğer her hata gibi bir hatadır.

Önce [mevcut issue'larda](https://github.com/y5ez3g/facadecode/issues) arama yapın, ardından Bug report veya Feature request şablonuyla yeni bir issue açın.

Bir hata için şunları belirtin:

- ne yaptığınızı, ne beklediğinizi ve bunun yerine ne olduğunu;
- aşağıdaki tabloda gösterildiği gibi ürünü ve sürümünü, ayrıca işletim sisteminizi;
- bir aracı sorununda hangi aracı CLI'nın ve hangi sürümünün söz konusu olduğunu;
- sorunu gösteren tüm günlük satırlarını (token'ları, anahtarları ve diğer özel bilgileri çıkararak). Facade Framework, günlüklerini Facade home klasörünüzün içindeki `framework/logs/` klasöründe tutar; `FACADE_HOME` başka bir klasörü belirtmedikçe Facade home klasörünüz `~/.facade` olur.

| Ürün | Sürümü nerede bulunur |
| --- | --- |
| Facade Framework | `facade <build>` çıktısını veren `facade --version` komutu. |
| Facade Extension | VS Code'un Extensions (Uzantılar) görünümünde Facade Code'un sürümü |

Bir fikir için yalnızca aklınızdaki değişikliği değil, neyi başarmak istediğinizi de anlatın.

Claude Code veya Codex gibi bir aracı CLI'nın kendisindeki bir sorun, o CLI'nın sağlayıcısının sorumluluğundadır. Facade Code bir CLI'yı yanlış başlattığında, yanlış okuduğunda veya ona yanlış yazdığında bunu burada bildirin.

## Derleme ve test

Her ürün kendi klasöründen, bağımsız olarak derlenir. Facade Framework ve Facade Extension testleri yalıtılmıştır: geçici Facade home klasörleri ve geçici düzenleyici profilleriyle, sahte aracı CLI'larıyla çalışırlar; böylece kendi aracılarınıza, düzenleyicinize veya CLI hesaplarınıza asla dokunmazlar. Bir derlemeyi elle denerken de aynısını yapın: [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home) dosyasında gösterildiği gibi geçici bir Facade home klasörü ve yeni düzenleyici klasörleri kullanın.

### Facade Framework

Rust'ı [rustup](https://rustup.rs) ile kurun. `framework/` içinde `rustup toolchain install`, `rust-toolchain.toml` dosyasının sabitlediği sürümü kurar. Windows'ta Rust, MSVC araç zinciriyle derlenir.

```sh
cd framework
cargo build
cargo fmt --check
rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # Windows'ta, PowerShell'de: scripts\test-all.ps1
```

`scripts/test-all.sh`, test paketini tek bir yalıtılmış geçici klasörde çalıştırır. Bir test başarısız olursa, yalıtılmış kullanıcı ana klasörüne yazılırsa veya çalıştırma sonunda bir süreç çalışmaya devam ederse betik hata verir. Commit başına derleme kontrolü ve stres testi gibi diğer kontroller için [Framework testleri](../../framework/quality/testing.md#commands) sayfasına bakın.

#### CLI ekleme

Sürücüyü `framework/crates/drivers/src/<cli>/` klasöründe oluşturun. Derleme sırasında CLI otomatik olarak kaydedilir.

1. [Kuralları](../../framework/spec/interfaces/cli-rule-format.md) `<cli>.json` dosyasına yazın. Rust’ı yalnızca JSON ile tanımlayamadığınız davranışlar için kullanın.
2. `mod.rs` içinde `Driver` türünü tanımlayın ve bu tür için `Program`, `Tools` ve `Reading` özelliklerini uygulayın. `Tools` uygulamasını ayrı bir `tools.rs` dosyasına taşıyabilirsiniz. Yalnızca `Launch::prepare` ve `Session::history` yöntemlerini kendiniz uygulamanız gerekir.
3. Terminal kayıtlarından özel verileri kaldırın ve kayıtları `framework/crates/drivers/tests/cases/<cli>/` klasörüne koyun. Dağıtıma giren her CLI için `input/` klasörüne yeniden oynatılabilen en az bir ekran ekleyin. Varsayılan olarak yalnızca `expect` alanındaki `interaction` değeri CLI’ın girdi beklediğini belirtir. Testler ekran düzenini, bildirimleri ve metin biçimini de değiştirir.

Kayıtları yeniden oynatırken testler CLI’ın girdi bekleyip beklemediğini ve ekranın `controls`, `notices` veya `lists` içindeki bir kalıpla eşleşip eşleşmediğini ayrı ayrı denetler. `dialogs/` kayıtlarında her iki denetim için de beklenen sonuç varsayılan olarak `hold` değeridir. Bu sonuçları `wait` ve `controls` ile ayrı ayrı belirleyebilirsiniz.

[Ayrıntılı yönergeler, örnekler ve test komutları (İngilizce)](../../../CONTRIBUTING.md#adding-a-cli)

### Facade Extension

`extension/.nvmrc` dosyasının belirttiği sürüm olan Node 24'ü kurun.

```sh
cd extension/vscode
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # Linux'ta: xvfb-run -a npm run test:integration
```

`npm run package`, Facade Framework'ün programlarını `extension/vscode/package.json` içindeki `facadeFrameworkVersion` değerinin belirttiği sürümden alır; değişikliğiniz `framework/` klasörünü değiştiriyorsa programları oradan derlemek için `FACADE_FRAMEWORK_PROGRAMS=source` değerini ayarlayın. Entegrasyon test paketi, `VSCODE_EXECUTABLE` değişkeninin belirttiği resmi VS Code'u kendi profili ve sahte CLI'larla çalıştırır. Bu değişkeni Linux ve Windows'ta ayarlayın; macOS'ta standart kurulum varsayılan olarak kullanılır. Ayrıntılar [Extension testleri](../../extension/quality/testing.md#commands) sayfasındadır.

### Belgeler

Deponun kök klasöründen Python 3.12 ile çalıştırılan `python3 -B ci/check_docs.py` komutu, belgelerdeki her göreli bağlantının bir dosyaya gittiğini ve kodun atıf yaptığı her kural kimliğinin tanımlı olduğunu kontrol eder. Yalnızca belgeleri değiştiren bir değişiklik, kodun okuduğu bir sayfayı değiştirmediği sürece kod test paketlerini değil, bu kontrolü çalıştırır. Kodun okuduğu sayfalar şunlardır: `docs/framework/spec/interfaces/` içindeki, Facade Framework'ün protokol testlerinin kontrol ettiği daemon ve keeper API sayfaları ile `python3 -B ci/acceptance.py table` komutunun yazdırdığıyla aynı olması gereken `docs/process/ci-acceptance.md`. Windows'ta `python3` yerine Python 3.12'nin `python` komutunu kullanın ve tablo komutunu `python -X utf8 -B ci/acceptance.py table` biçiminde çalıştırın.

## Değişiklik yapmak

### Başlamadan önce

- **Davranış, spesifikasyonundan başlar.** Bir davranış değişikliğini önce tartışmak için bir issue açın ya da değişikliğin uyguladığı kurala işaret edin. Facade Framework ve Facade Extension davranışlarını [docs/framework/](../../framework/README.md) ve [docs/extension/](../../extension/README.md) içinde `NET-12` veya `PICK-3` gibi numaralı kurallar olarak tanımlar.
- **Yayımlanmış arayüzler ve saklanan veriler önce depo sahibinin onayını gerektirir.** Bu, [uyumluluk incelemesinde](../../framework/islands/engineering.md#compatibility-contracts) belirtildiği gibi daemon ve keeper protokollerini, veritabanını, kimlikleri ve ürünlerin kaydettiği dosyaları kapsar (ENG-8).
- **README dosyaları önce depo sahibinin onayını gerektirir**: [README onayı](../../../AGENTS.md#readme-approval) kuralında belirtildiği gibi, bir README dosyasını oluşturmadan, düzenlemeden, silmeden, çevirmeden, yeniden adlandırmadan veya taşımadan önce bu onayı alın.
- **Bağımlılık yükseltmelerini depo sahibi başlatır.** Yeni veya farklı bir bağımlılık gerektiren bir değişiklik bunun nedenini belirtir ve lock dosyası değişikliğini aynı commit'te içerir (DEV-6).
- **Basit tutun.** İncelemeler depo sahibinin [ürün ilkelerini](../../framework/islands/engineering.md#product-principles) uygular: önce olağan yolu mükemmel hâle getirin; karmaşıklığı yalnızca bir güvenlik açığı veya olağan yolda veri kaybı için ekleyin; en basit sürümü yapın ve ancak bir stres testi başarısız olduktan sonra optimize edin; kimsenin görmediği bir sorun için ne kod ne de test yazın.

### Spesifikasyon, kod ve testler birlikte

- Önce davranışın sahibi olan kuralı, sonra ona atıf yapan sayfaları, sonra da kodu değiştirin. Belgeler kodla aynı değişiklikte değişir (ENG-10).
- Bir değişikliğin uyguladığı veya değiştirdiği kuralların kimliklerini kod yorumlarında, test adlarında ve commit mesajlarında belirtin. Yayımlanmış bir kimlik asla yeniden kullanılmaz.
- Birim testleri kapsadıkları kodla birlikte değişir; ortaya çıkmış bir hatanın düzeltmesi, o düzeltme olmadan başarısız olan bir testle birlikte gelir (ENG-17, DEV-21). Bir sonuca varmadan önce başarısız olan bir testi tek başına yeniden çalıştırın (ENG-22).
- Facade Extension, bir kişinin okuduğu her metni aynı değişiklikte çevirir. Bkz. [Yerelleştirme](#yerelleştirme).

### Dallar ve geçmiş

`main` dalından, hiçbir yerel veya uzak dalın kullanmadığı bir sonraki numarayla `feature/<number>-<name>` adlı bir dal açın. `main` yalnızca incelemeden sonra `--no-ff` ile yapılan merge'leri kabul eder; böylece her pull request bir merge commit'i olarak girer.

Facade Framework ve Facade Extension'da dal düz bir çizgidir ([geçmiş](../../framework/islands/engineering.md#history)):

- Dal, `main` ve ardından değiştirdiği her ada için bir commit'ten oluşur: merge commit'leri ve yarım kalmış iş commit'leri olmaz, dal merge edildiğinde de geride hiçbir `fixup!` kalmaz (ENG-2). Ada (island), kodun kendi arayüzüne sahip bir parçasıdır ve her ürünün mimarisinde listelenir ([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands)); bir adadaki değişiklik bir commit'tir.
- `framework/` içinde her commit derlenir ve Cargo, `Cargo.lock` dosyasını olduğu gibi bırakır (ENG-3). CI, `framework/` klasörünü değiştiren bir pull request'in her commit'ini derler.
- Bir incelemeye yanıt vermek için bir `fixup! <title of the commit it fixes>` commit'i ekleyin ve merge'den önce fixup'ları `git rebase --autosquash <base>` ile squash edin.

### Commit mesajları

Commit mesajları İngilizce yazılır. Facade Framework ve Facade Extension için başlık `<crate or module>: <what it does>` biçimindedir; örneğin `daemon: …`, `panel: …`, `extension tests: …` veya `docs/extension: …`. Gövde, değişen parçanın neyi üstlendiğini, nasıl bölündüğünü ve hangi davranışın değiştiğini söyler ve kural kimliklerini belirtir. Kod ve yorumları gibi bir mesaj da kodun ne yaptığını söyler: island, freeze, spec veya step gibi süreç sözcükleri ve planlama dosyalarına bağlantılar içermez (ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

Bu örnek yalnızca biçimi gösterir; gerçek bir değişiklik değildir.

## Pull request'ler

- Pull request'i `main` dalına karşı açın ve şunları belirtin:
  - neyin neden değiştiğini ve uyguladığı veya değiştirdiği kuralların kimliklerini;
  - hangi kontrolleri sonuçlarıyla birlikte çalıştırdığınızı ve hangilerini çalıştıramadığınızı; örneğin sahip olmadığınız bir işletim sisteminde entegrasyon test paketi.
- CI, bir pull request'in değiştirdiği yollara göre çalışır: `framework/` için `Framework checks`; `extension/`, `framework/` ve `docs/extension/` için `Extension checks`; Facade Extension ve Facade Framework kodu için `Extension Remote SSH`; her iki ürün, bunların belgeleri ve `ci/` için `CI acceptance shadow`. Başarısız olanı düzeltin.
- İnceleme olmadan hiçbir şey `main` dalına ulaşmaz. Her pull request'i depo sahibi merge eder ve her sürümü depo sahibi yayımlar.

## Yerelleştirme

- **Facade Extension**, bir kişinin okuduğu her metni İngilizce ve on bir dilde (`zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr` ve `pl`), o metni gösteren kodla aynı değişiklikte sunar (DEV-18). Bir metni `vscode.l10n.t` veya bir manifest `%key%` üzerinden gösterin, `node scripts/l10n.mjs export` komutunu çalıştırın, `extension/l10n/` içindeki yeni metinleri çevirin ve `node scripts/l10n.mjs check` komutunu çalıştırın (DEV-19). Facade Framework, Facade Extension, CLI, YOLO ve CLI'ların adları çevrilmez (DEV-20).
- **Depo belgeleri:** [docs/locales/](../README.md), README'nin, bu kılavuzun ve güvenlik politikasının çevirilerini barındırır. Bunlar İngilizce dosyaları izler; ikisi arasında fark olduğunda İngilizce dosyalar geçerlidir.

## Lisans

Katkıda bulunarak katkılarınızın projenin [MIT lisansı](../../../LICENSE.txt) altında lisanslanmasını kabul etmiş olursunuz. İmzalamanız gereken bir katkıda bulunan lisans sözleşmesi ve eklemeniz gereken bir sign-off yoktur.
