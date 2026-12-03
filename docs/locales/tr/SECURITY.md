# Güvenlik politikası

> Bu, [SECURITY.md](../../../SECURITY.md) dosyasının çevirisidir. İkisi arasında fark olduğunda İngilizce dosya geçerlidir.

Bu politika, Facade Code’da neyin güvenlik açığı sayıldığını, bir açığın nasıl bildirileceğini ve bildirimlere nasıl yanıt verdiğimizi açıklar. Facade Framework, Facade Extension ve Facade IDE’yi [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) adresinde herkese açık olarak geliştiriyoruz.

**Lütfen güvenlik açıklarını herkese açık issue'lar veya pull request'ler üzerinden bildirmeyin.** Bunları [Güvenlik açığı bildirme](#güvenlik-açığı-bildirme) bölümünde anlatıldığı gibi gizli olarak bildirin.

## Kapsam

Bu politika, Facade Code'un ürünlerini bu deponun derleyip yayımladığı hâliyle kapsar:

- Facade Framework: `facade` ve `facade-mcp` programları, bunların çalıştırdığı hizmetler ve kurulum betikleri;
- Facade Extension: VS Code Marketplace, Open VSX ve GitHub Releases üzerindeki çalışma alanı uzantısı ve Pencere Bileşeni (Window Component);
- Facade IDE, birlikte sunduğu VS Code kodu da dahil olmak üzere;
- bunları derleyen, imzalayan ve yayımlayan iş akışları ile `facadecode.com/install.sh`, `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt` dosyalarını ve `facadecode.com/releases/` altındaki dosyaları sunan sürüm yansısı.

facadecode.com sitesinin geri kalanı kapsam dışındadır.

Başta Facade Framework'ün [güvenlik modeli](../../framework/spec/security.md) olmak üzere ürünlerin spesifikasyonlarına göre yapılamayan bir şeyi birinin yapmasına olanak tanıyan her şeyi bildirin. Örneğin:

- başka bir işletim sistemi kullanıcısının Facade hizmetlerinize, bunların soketine veya kanalına ya da aracılarınızın çalıştırmalarına ait dosyalara erişmesi;
- bir aracının, bir Guest'in veya başka bir MCP istemcisinin farklı bir aracı gibi davranması ya da YOLO kapalıyken Facade'ın araçları üzerinden oluşturma ağacının dışındaki aracılara erişmesi;
- bir çalıştırma token'ının veya başka bir kimlik bilgisinin, güvenlik modeline göre asla bulunmadığı bir yerde, örneğin veri deposunda, başlatma notlarında veya günlüklerde tutulması ya da gösterilmesi;
- `facade machine` komutunun Facade'a ait olmayan bir `authorized_keys` satırı eklemesi veya kaldırması;
- Facade Extension panelinin bir CLI'dan, bir aracıdan veya bir klasörden gelen metinleri düz metin yerine HTML ya da komut bağlantısı olarak göstermesi veya kendi paketlenmiş dosyaları dışında herhangi bir şey yüklemesi;
- Facade Extension'ın verileri makinenizin dışına Facade Framework üzerinden olmayan bir yolla göndermesi;
- yayımlanmış bir dosyanın, yayın iş akışının derleyip kontrol ettiği dosyadan farklı olması.

Aşağıdakiler, güvenlik modelinin [Yapılmayanlar](../../framework/spec/security.md#not-done) ve [Neden böyle çalışır](../../framework/spec/security.md#why-it-works-this-way) bölümlerinin açıkladığı gibi, güvenlik açığı değil, belgelenmiş tasarım kararlarıdır:

- **Varsayılan olarak açık YOLO.** Aracılar CLI'larının onay istemleri olmadan çalışır ve herhangi bir aracı, Facade Code'un ulaşabildiği her yönetilen aracıyı bulabilir, ona mesaj gönderebilir, onu durdurabilir, ekranını okuyabilir ve ona metin yazabilir. Aracılar bu şekilde birlikte çalışır. Her CLI'nın kendi onaylarını ve korumalı alanını sürdürmek ve her aracıyı kendi oluşturma ağacıyla sınırlamak için Facade home klasörünüzdeki `facade.json` dosyasında `yolo` ayarını kapatın.
- **YOLO'nun kapalı olması bir korumalı alan değildir.** Facade'ın araçlarını sınırlar. Komut çalıştırabilen bir CLI, sizin adınıza hareket eden `facade` komutunu yine de çalıştırabilir.
- **İşletim sistemi kullanıcınız olarak çalışan kod.** Sınır, işletim sistemi kullanıcısıdır: sizin kullanıcı hesabınızla çalışan her süreç Facade'ın hizmetlerini açabilir ve aracı çalıştırmalarına ait dosyaları okuyabilir.
- **Bağlı makineler.** Bağladığınız makineler birbirine, aralarındaki SSH oturum açma erişimi kadar güvenir ve `facade machine add` komutunun kurduğu anahtar tam bir oturum açmaya izin verir.
- **Üçüncü taraf yazılımlar.** Claude Code ve Codex gibi aracı CLI'ları, VS Code, diğer uzantılar ve bağımlılıklar kendi sağlayıcılarının sorumluluğundadır: bunlardaki bir sorunu sağlayıcıya bildirin. Facade Code sorunu istismar edilebilir hâle getiriyorsa veya etkilenen bir sürümü birlikte sunuyorsa burada bildirin.

Bilinen ancak hakkında henüz karar verilmemiş zayıflıklar, güvenlik modelinin [Tutarsızlıklar ve açık sorular](../../framework/spec/security.md#inconsistencies-and-open-questions) bölümünde listelenir; örneğin komut satırlarındaki çalıştırma token'ları. Orada listelenenden fazlasını gösterebiliyorsanız bunlardan birini bildirin.

## Desteklenen sürümler

Güvenlik düzeltmeleri, etkilenen her ürünün yeni bir sürümüyle gelir. Yalnızca en son kararlı sürüm desteklenir; GitHub'daki bir Pre-release, test için bir adaydır.

| Ürün | Desteklenen | Nerede yayımlanır |
| --- | --- | --- |
| Facade Framework | en son kararlı sürüm | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), ayrıca kurulum betiği aracılığıyla |
| Facade Extension | en son kararlı sürüm | VS Code Marketplace, Open VSX ve GitHub Releases |
| Facade IDE (önizleme) | en son kararlı sürüm | GitHub Releases |

Her Facade Extension paketi, manifestinin belirttiği Facade Framework sürümünü taşır; bu nedenle Facade Extension kullanıcıları bir Facade Framework düzeltmesini yeni bir Facade Extension sürümüyle alır.

## Güvenlik açığı bildirme

Güvenlik açığını GitHub üzerinden gizli olarak bildirin: deponun [güvenlik açığı bildirim formunu](https://github.com/y5ez3g/facadecode/security/advisories/new) açın veya deponun [güvenlik bültenleri](https://github.com/y5ez3g/facadecode/security/advisories) sayfasında **Report a vulnerability** seçeneğini seçin. Raporu yalnızca siz, depo sahibi ve depo sahibinin yardım istediği kişiler okuyabilir.

Şunlardan verebildiğiniz kadarını ekleyin:

- [Hatalar ve fikirler](CONTRIBUTING.md#hatalar-ve-fikirler) bölümünde gösterildiği gibi bulduğunuz ürünü ve sürümü, ayrıca işletim sisteminizi;
- bir saldırganın neler yapabileceğini ve bunun için önce neye ihtiyaç duyduğunu, örneğin makinenize veya işletim sistemi hesabınıza erişim;
- sorunun nasıl yeniden üretileceğini (olabildiğince kısa biçimde ve varsa bir kavram kanıtıyla birlikte);
- bağlı olduğu ayarları; örneğin YOLO'nun açık olup olmadığını, hangi aracı CLI'larının çalıştığını ve hangi makinelerin bağlı olduğunu;
- güvenlik açığı içeren bir bağımlılık veya VS Code kodu için, onu hangi sürümün birlikte sunduğunu ve Facade Code'un ona nasıl ulaştığını.

Gerçek token'ları, anahtarları ve başkalarının verilerini eklemeyin.

## Sonra ne olur

1. **İlk yanıt** rapor üzerinden 7 gün içinde size ulaşır. O zamana kadar bir yanıt alamazsanız rapora yeniden yorum yazın; bu da yanıtsız kalırsa, bir raporun yanıt beklediğini söyleyen bir issue açın ve güvenlik açığının hiçbir ayrıntısını bu issue'ya koymayın.
2. **Depo sahibi raporu sizinle birlikte değerlendirir**: bunun bir güvenlik açığı olup olmadığını, ne kadar ciddi olduğunu ve hangi sürümleri etkilediğini. Güvenlik açığı değilse nedeni size açıklanır.
3. **Düzeltme gizli olarak hazırlanır** ve etkilenen her ürünün yeni bir sürümünde yayımlanır. Hedef, raporunuzdan itibaren 90 gün içinde bir sürüm yayımlamaktır.
4. **Düzeltme ve güvenlik bülteni birlikte yayımlanır**; bu, düzeltmeyi içeren bir sürüm çıktığında olur. Bkz. [Açığın ifşası ve güvenlik bültenleri](#açığın-ifşası-ve-güvenlik-bültenleri).

## Açığın ifşası ve güvenlik bültenleri

Facade Code koordineli ifşa ilkesini izler: lütfen güvenlik açığını, bülteni yayımlanana kadar gizli tutun. Raporunuzdan itibaren 90 gün içinde hiçbir sürüm açığı düzeltmezse depo sahibi sizinle bir yayım tarihi üzerinde anlaşır.

Bülten, etkilenen ve düzeltilmiş sürümleri ve uygun olduğunda bir CVE kimliğini belirtir; depo sahibi bu kimliği, bir CVE Numbering Authority olan GitHub'dan talep eder. Yayımlanmış bültenler deponun [güvenlik bültenleri](https://github.com/y5ez3g/facadecode/security/advisories) sayfasındadır ve sürüm notları güvenlik düzeltmelerini ilk sırada listeler.

## Güvenli liman

Bu politika kapsamında bir güvenlik açığını iyi niyetle araştırır ve bildirirseniz depo sahibi bu nedenle size karşı yasal işlem başlatmayacaktır. İyi niyet, şunları yapmanız demektir:

- yalnızca size ait olan veya kullanma izninizin bulunduğu makinelerde, hesaplarda ve aracılarda test etmeniz;
- deneylerinizi geçici bir Facade home klasöründe yürütmeniz, asla başkalarının aracılarına, makinelerine veya verilerine karşı yürütmemeniz;
- güvenlik açığını gösterdiğiniz anda durmanız ve karşılaştığınız, size ait olmayan hiçbir şeyi saklamamanız;
- güvenlik açığını, bülteni yayımlanana veya üzerinde anlaştığınız tarih gelene kadar gizli tutmanız.

## Atıf

Bülten, adınızın verilmemesini istemediğiniz sürece sizi bildiren kişi olarak anar.
