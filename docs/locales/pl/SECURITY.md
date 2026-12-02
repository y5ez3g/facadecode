# Polityka bezpieczeństwa

> To jest tłumaczenie pliku [SECURITY.md](../../../SECURITY.md). Tam, gdzie oba pliki się różnią, pierwszeństwo ma plik angielski.

Ta polityka wyjaśnia, co w Facade Code uznaje się za lukę bezpieczeństwa, jak ją zgłosić i jak na nią reagujemy. Facade Framework, Facade Extension i Facade IDE rozwijamy publicznie w repozytorium [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

**Prosimy nie zgłaszać luk bezpieczeństwa przez publiczne zgłoszenia (issues) ani pull requesty.** Zgłaszaj je poufnie, jak opisuje sekcja [Zgłaszanie luki](#zgłaszanie-luki).

## Zakres

Ta polityka obejmuje produkty Facade Code w takiej postaci, w jakiej to repozytorium je buduje i wydaje:

- Facade Framework: programy `facade` i `facade-mcp`, usługi, które uruchamiają, oraz ich skrypty instalacyjne;
- Facade Extension: rozszerzenie obszaru roboczego i jego Window Component (Składnik okna Facade Code), w VS Code Marketplace, Open VSX i GitHub Releases;
- Facade IDE, w tym dostarczany z nim kod VS Code;
- workflowy, które je budują, podpisują i wydają, oraz serwer lustrzany wydań, który udostępnia `facadecode.com/install.sh`, `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt` i pliki w `facadecode.com/releases/`.

Pozostała część witryny facadecode.com jest poza zakresem.

Zgłaszaj wszystko, co pozwala komuś zrobić to, czego według specyfikacji produktów nie da się zrobić, poczynając od [modelu bezpieczeństwa](../../framework/spec/security.md) Facade Framework. Na przykład:

- inny użytkownik systemu operacyjnego uzyskuje dostęp do Twoich usług Facade, ich gniazda lub potoku albo plików uruchomień Twoich agentów;
- agent, Guest lub inny klient MCP działa jako inny agent albo przy wyłączonym YOLO dociera przez narzędzia Facade do agentów spoza swojego drzewa utworzenia;
- token uruchomienia lub inne dane uwierzytelniające są przechowywane lub pokazywane tam, gdzie według modelu bezpieczeństwa nigdy ich nie ma, na przykład w magazynie danych, komunikatach startowych lub logach;
- `facade machine` dodaje lub usuwa wiersz w `authorized_keys`, który nie należy do Facade;
- panel Facade Extension wyświetla tekst pochodzący z CLI, od agenta lub z nazwy folderu jako HTML lub link polecenia, a nie jako zwykły tekst, albo ładuje cokolwiek poza własnymi dołączonymi plikami;
- Facade Extension wysyła dane poza Twoją maszynę inaczej niż przez Facade Framework;
- wydany plik różni się od tego, który zbudował i sprawdził workflow wydania.

Poniższe elementy to udokumentowane założenia projektowe, a nie luki, co wyjaśniają sekcje [Czego nie zrobiono](../../framework/spec/security.md#not-done) i [Dlaczego to tak działa](../../framework/spec/security.md#why-it-works-this-way) modelu bezpieczeństwa:

- **YOLO, domyślnie włączone.** Agenci działają bez monitów o zatwierdzenie ze strony swoich CLI, a każdy agent może znajdować każdego zarządzanego agenta, do którego dociera Facade Code, wysyłać mu wiadomości, zatrzymywać go, odczytywać jego ekran i wpisywać do niego tekst. Tak agenci współpracują. Wyłącz `yolo` w `facade.json` swojego katalogu Facade home, aby zachować własne monity o zatwierdzenie i piaskownicę każdego CLI oraz ograniczyć każdego agenta do jego własnego drzewa utworzenia.
- **Wyłączone YOLO nie jest piaskownicą.** Ogranicza ono narzędzia Facade. CLI, które może uruchamiać polecenia, nadal może uruchomić `facade`, które działa jako Ty.
- **Kod działający jako Twój użytkownik systemu operacyjnego.** Granicą jest użytkownik systemu operacyjnego: każdy proces działający jako Ty może otworzyć usługi Facade i czytać pliki uruchomień Facade.
- **Połączone maszyny.** Maszyny, które połączysz, ufają sobie nawzajem w takim samym stopniu, w jakim pozwalają na to ich logowania SSH, a klucz, który instaluje `facade machine add`, pozwala na pełne logowanie.
- **Oprogramowanie innych firm.** Za CLI agentów, takie jak Claude Code i Codex, a także za VS Code, inne rozszerzenia i zależności odpowiadają ich dostawcy: problem w nich zgłoś dostawcy. Zgłoś go tutaj, jeśli Facade Code umożliwia jego wykorzystanie lub dostarcza wersję, której ten problem dotyczy.

Słabości, które są znane, ale jeszcze nierozstrzygnięte, wymienia sekcja [Niespójności i otwarte pytania](../../framework/spec/security.md#inconsistencies-and-open-questions) modelu bezpieczeństwa, na przykład tokeny uruchomień w wierszach poleceń. Zgłoś którąś z nich, jeśli możesz wykazać więcej, niż tam opisano.

## Obsługiwane wersje

Poprawki bezpieczeństwa ukazują się w nowym wydaniu każdego produktu, którego dotyczą. Obsługiwane jest tylko najnowsze stabilne wydanie; wersja wstępna (Pre-release) na GitHubie służy jako kandydat do testów.

| Produkt | Obsługiwane | Gdzie jest wydawany |
| --- | --- | --- |
| Facade Framework | najnowsze stabilne wydanie | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), także przez jego skrypt instalacyjny |
| Facade Extension | najnowsze stabilne wydanie | VS Code Marketplace, Open VSX i GitHub Releases |
| Facade IDE (wersja zapoznawcza) | najnowsze stabilne wydanie | GitHub Releases |

Każdy pakiet Facade Extension zawiera wydanie Facade Framework wskazane w jego manifeście, więc użytkownicy Facade Extension otrzymują poprawkę Facade Framework w nowym wydaniu Facade Extension.

## Zgłaszanie luki

Zgłoś lukę poufnie przez GitHub: otwórz [formularz zgłaszania luk](https://github.com/y5ez3g/facadecode/security/advisories/new) repozytorium albo wybierz **Report a vulnerability** na jego stronie [biuletynów bezpieczeństwa](https://github.com/y5ez3g/facadecode/security/advisories). Raport mogą przeczytać tylko Ty, właściciel repozytorium i osoby, które właściciel poprosi o pomoc.

Podaj tyle, ile możesz, z następujących informacji:

- produkt i wersję, ustalone tak, jak pokazuje sekcja [Błędy i pomysły](CONTRIBUTING.md#błędy-i-pomysły), oraz swój system operacyjny;
- co może zrobić atakujący i czego najpierw potrzebuje, na przykład dostępu do Twojej maszyny lub Twojego konta w systemie operacyjnym;
- jak odtworzyć lukę, możliwie najkrócej, z dowodem koncepcji, jeśli go masz;
- ustawienia, od których luka zależy, na przykład czy YOLO jest włączone, które CLI agentów działają i które maszyny są połączone;
- w przypadku podatnej zależności lub kodu VS Code: które wydanie dostarcza podatny element i jak Facade Code do niego dociera.

Pomiń prawdziwe tokeny, klucze i dane innych osób.

## Co dalej

1. **Pierwszą odpowiedź otrzymasz** w raporcie w ciągu 7 dni. Jeśli do tego czasu nie dostaniesz żadnej wiadomości, ponownie skomentuj raport; jeśli i to pozostanie bez odpowiedzi, otwórz zgłoszenie (issue) z informacją, że raport czeka na odpowiedź, i nie umieszczaj w nim żadnych szczegółów luki.
2. **Właściciel ocenia raport** razem z Tobą: czy chodzi o lukę, jak jest poważna i których wersji dotyczy. Jeśli to nie jest luka, dowiesz się dlaczego.
3. **Poprawka jest przygotowywana poufnie** i wydawana w nowej wersji każdego produktu, którego dotyczy. Celem jest wydanie w ciągu 90 dni od Twojego raportu.
4. **Poprawka i biuletyn bezpieczeństwa są publikowane razem**, gdy tylko wydanie będzie zawierać poprawkę. Zob. [Ujawnianie i biuletyny bezpieczeństwa](#ujawnianie-i-biuletyny-bezpieczeństwa).

## Ujawnianie i biuletyny bezpieczeństwa

Facade Code stosuje skoordynowane ujawnianie: prosimy zachować lukę w tajemnicy, dopóki nie zostanie opublikowany jej biuletyn bezpieczeństwa. Jeśli żadne wydanie nie naprawi jej w ciągu 90 dni od Twojego raportu, właściciel uzgadnia z Tobą datę publikacji.

Biuletyn bezpieczeństwa podaje wersje, których dotyczy luka, i wersje z poprawką oraz, jeśli ma to zastosowanie, identyfikator CVE, o który właściciel występuje do GitHuba, będącego CVE Numbering Authority. Opublikowane biuletyny bezpieczeństwa znajdują się na stronie [biuletynów bezpieczeństwa](https://github.com/y5ez3g/facadecode/security/advisories) repozytorium, a informacje o wydaniu wymieniają poprawki bezpieczeństwa jako pierwsze.

## Bezpieczna przystań

Jeśli w dobrej wierze badasz i zgłaszasz lukę zgodnie z tą polityką, właściciel nie podejmie przeciwko Tobie z tego powodu kroków prawnych. Działanie w dobrej wierze oznacza, że:

- testujesz tylko na maszynach, kontach i agentach, które należą do Ciebie lub z których masz pozwolenie korzystać;
- przeprowadzasz eksperymenty w tymczasowym katalogu Facade home, nigdy na agentach, maszynach ani danych innych osób;
- przerywasz, gdy tylko wykażesz lukę, i nie zatrzymujesz niczego, na co natrafisz, a co nie należy do Ciebie;
- zachowujesz lukę w tajemnicy, dopóki nie zostanie opublikowany jej biuletyn bezpieczeństwa lub nie nadejdzie uzgodniona data.

## Uznanie autorstwa

Biuletyn bezpieczeństwa wymienia Cię jako osobę zgłaszającą, chyba że poprosisz o zachowanie anonimowości.
