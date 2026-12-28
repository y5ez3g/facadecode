# Jak współtworzyć Facade Code

> To jest tłumaczenie pliku [CONTRIBUTING.md](../../../CONTRIBUTING.md). Tam, gdzie oba pliki się różnią, pierwszeństwo ma plik angielski.

Facade Code uruchamia CLI agentów, takie jak Claude Code i Codex, obok Twojego kodu i umożliwia agentom współpracę między oknami i maszynami. Publicznie rozwijamy dwa produkty w repozytorium [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

| Produkt | Czym jest | Kod |
| --- | --- | --- |
| Facade Framework | Uruchamia CLI agentów na Twoich maszynach, z `facade` dla użytkowników i skryptów oraz `facade-mcp` dla agentów i aplikacji | `framework/`, w języku Rust |
| Facade Extension | Wprowadza tych agentów do VS Code: panel agentów i ich terminali | `extension/vscode/`, w języku TypeScript |

Ten przewodnik opisuje, jak zgłosić błąd lub zaproponować pomysł, jak zbudować i przetestować każdy produkt oraz jak zmiana trafia do `main`. Luki bezpieczeństwa zgłaszaj poufnie, zgodnie z [SECURITY.md](SECURITY.md). Agenci programistyczni stosują się także do [AGENTS.md](../../../AGENTS.md).

## Błędy i pomysły

Zgłoszenia (issues) są przeznaczone na błędy i pomysły. Aby dowiedzieć się, jak działa Facade Code, przeczytaj [README](README.md) i [dokumentację](../../README.md); pomyłka w nich jest takim samym błędem jak każdy inny.

Najpierw przeszukaj [istniejące zgłoszenia](https://github.com/y5ez3g/facadecode/issues), a potem otwórz nowe, korzystając z szablonu Bug report lub Feature request.

W przypadku błędu podaj:

- jakie działania podjęto, czego oczekiwano i co stało się zamiast tego;
- który produkt i w jakiej wersji, jak pokazuje tabela poniżej, oraz swój system operacyjny;
- przy problemie z agentem: które CLI agenta i w jakiej wersji;
- ewentualne wiersze logów, które pokazują problem, z usuniętymi tokenami, kluczami i innymi prywatnymi danymi. Facade Framework przechowuje swoje logi w `framework/logs/` w Twoim katalogu Facade home, którym jest `~/.facade`, chyba że `FACADE_HOME` wskazuje inny folder.

| Produkt | Gdzie znaleźć jego wersję |
| --- | --- |
| Facade Framework | `facade --version` wypisuje `facade <build>`. |
| Facade Extension | Wersja Facade Code w widoku Extensions (Rozszerzenia) w VS Code |

W przypadku pomysłu napisz, co chcesz osiągnąć, a nie tylko jaką zmianę masz na myśli.

Problem w samym CLI agenta, takim jak Claude Code czy Codex, leży w gestii dostawcy tego CLI. Zgłoś go tutaj, jeśli Facade Code nieprawidłowo uruchamia CLI, odczytuje z niego dane lub wpisuje do niego tekst.

## Budowanie i testowanie

Każdy produkt buduje się osobno, ze swojego folderu. Testy Facade Framework i Facade Extension są izolowane: używają tymczasowych katalogów Facade home i profili edytora oraz atrap CLI agentów, więc nigdy nie ingerują w Twoich własnych agentów, edytor ani konta CLI. Postępuj tak samo, gdy ręcznie wypróbowujesz zbudowaną wersję: użyj tymczasowego katalogu Facade home, jak pokazuje [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home), i nowych folderów edytora.

### Facade Framework

Zainstaluj Rust za pomocą [rustup](https://rustup.rs). W `framework/` polecenie `rustup toolchain install` instaluje wersję ustaloną w `rust-toolchain.toml`. W systemie Windows Rust kompiluje przy użyciu toolchaina MSVC.

```sh
cd framework
cargo build
cargo fmt --check
rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # w systemie Windows, w PowerShell: scripts\test-all.ps1
```

`scripts/test-all.sh` uruchamia zestaw testów w jednym odizolowanym katalogu tymczasowym. Skrypt kończy się niepowodzeniem, jeśli test nie przejdzie, nastąpi zapis w odizolowanym katalogu domowym lub po zakończeniu testów pozostanie uruchomiony proces. Pozostałe kontrole, w tym sprawdzanie kompilacji każdego commita i test przeciążeniowy, opisuje [Testowanie Facade Framework](../../framework/quality/testing.md#commands).

#### Dodawanie CLI

Utwórz sterownik w katalogu `framework/crates/drivers/src/<cli>/`. Podczas kompilacji CLI zostanie zarejestrowane automatycznie.

1. Zapisz [reguły](../../framework/spec/interfaces/cli-rule-format.md) w pliku `<cli>.json`. W języku Rust zaimplementuj tylko te zachowania, których nie da się opisać w JSON.
2. W pliku `mod.rs` zdefiniuj strukturę `Driver` i zaimplementuj dla niej cechy `Program`, `Tools` i `Reading`. Implementację `Tools` możesz przenieść do osobnego pliku `tools.rs`. Tylko metody `Launch::prepare` i `Session::history` wymagają własnej implementacji.
3. Usuń prywatne dane z nagrań terminala i umieść nagrania w `framework/crates/drivers/tests/cases/<cli>/`. Dla każdego CLI dołączonego do wydania dodaj do `input/` co najmniej jeden ekran, który test może odtworzyć. Domyślnie tylko wartość `interaction` w polu `expect` oznacza oczekiwanie na dane wejściowe. Testy zmieniają też układ ekranu, powiadomienia i styl tekstu.

Podczas odtwarzania testy osobno sprawdzają, czy CLI czeka na dane wejściowe i czy zawartość ekranu pasuje do wzorca z `controls`, `notices` lub `lists`. W nagraniach z `dialogs/` oba oczekiwane wyniki domyślnie przyjmują wartość `hold`. Możesz je ustawić niezależnie w polach `wait` i `controls`.

[Pełna instrukcja, przykłady i polecenia do uruchamiania testów (po angielsku)](../../../CONTRIBUTING.md#adding-a-cli)

### Facade Extension

Zainstaluj Node 24, czyli wersję wskazaną w `extension/.nvmrc`.

```sh
cd extension/vscode
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # w systemie Linux: xvfb-run -a npm run test:integration
```

`npm run package` pobiera programy Facade Framework z wydania wskazanego przez `facadeFrameworkVersion` w `extension/vscode/package.json`; jeśli Twoja zmiana obejmuje `framework/`, ustaw `FACADE_FRAMEWORK_PROGRAMS=source`, aby zbudować je z tego folderu. Zestaw testów integracyjnych uruchamia oficjalny VS Code wskazany przez `VSCODE_EXECUTABLE`, z własnym profilem i atrapami CLI. Ustaw tę zmienną w systemach Linux i Windows; w systemie macOS domyślna jest standardowa instalacja. Szczegóły zawiera [Testowanie Facade Extension](../../extension/quality/testing.md#commands).

### Dokumentacja

Polecenie `python3 -B ci/check_docs.py`, uruchomione z katalogu głównego repozytorium przy użyciu Pythona 3.12, sprawdza, czy każdy względny link w dokumentacji prowadzi do pliku i czy każdy identyfikator reguły cytowany w kodzie jest zdefiniowany. Zmiana samej dokumentacji uruchamia tę kontrolę, a nie zestawy testów kodu, chyba że zmienia stronę, którą czyta kod: strony API demona i keepera w `docs/framework/spec/interfaces/`, sprawdzane przez testy protokołu Facade Framework, lub `docs/process/ci-acceptance.md`, który musi być identyczny z tym, co wypisuje `python3 -B ci/acceptance.py table`. W systemie Windows uruchamiaj `python` z Pythona 3.12 zamiast `python3`, a tabelę generuj poleceniem `python -X utf8 -B ci/acceptance.py table`.

## Wprowadzanie zmian

### Zanim zaczniesz

- **Zachowanie zaczyna się od specyfikacji.** Aby omówić zmianę zachowania, najpierw otwórz zgłoszenie albo wskaż regułę, którą zmiana realizuje. Facade Framework i Facade Extension określają swoje zachowanie jako numerowane reguły, takie jak `NET-12` czy `PICK-3`, w [docs/framework/](../../framework/README.md) i [docs/extension/](../../extension/README.md).
- **Opublikowane interfejsy i zapisane dane wymagają najpierw akceptacji właściciela repozytorium.** Dotyczy to protokołów demona i keepera, bazy danych, identyfikatorów oraz plików zapisywanych przez produkty, jak mówi [przegląd zgodności](../../framework/islands/engineering.md#compatibility-contracts) (ENG-8).
- **Pliki README wymagają najpierw akceptacji właściciela**, przed utworzeniem, edycją, usunięciem, przetłumaczeniem, zmianą nazwy lub przeniesieniem któregokolwiek z nich, jak stanowi zasada [akceptacji README](../../../AGENTS.md#readme-approval).
- **Aktualizacje zależności inicjuje właściciel.** Zmiana, która wymaga nowej lub innej zależności, uzasadnia to i zawiera odpowiednią zmianę pliku lockfile w tym samym commicie (DEV-6).
- **Zachowaj prostotę.** Przeglądy kierują się [zasadami produktowymi](../../framework/islands/engineering.md#product-principles) właściciela: najpierw spraw, by typowa ścieżka działała znakomicie; dodawaj złożoność tylko z powodu luki bezpieczeństwa lub utraty danych na typowej ścieżce; buduj najprostszą wersję i optymalizuj dopiero wtedy, gdy test przeciążeniowy nie przejdzie; nie pisz kodu ani testu dla problemu, którego nikt nie widział.

### Specyfikacja, kod i testy razem

- Najpierw zmień regułę, która odpowiada za dane zachowanie, potem strony, które ją cytują, a na końcu kod. Dokumenty zmieniają się w tej samej zmianie co kod (ENG-10).
- Identyfikatory reguł, które zmiana realizuje lub zmienia, cytuj w komentarzach w kodzie, nazwach testów i opisach commitów. Identyfikator, który trafił do wydania, nigdy nie jest używany ponownie.
- Testy jednostkowe zmieniają się razem z kodem, który obejmują, a poprawka ujawnionego błędu zawiera test, który bez niej nie przechodzi (ENG-17, DEV-21). Zanim wyciągniesz wnioski, uruchom ponownie sam niezaliczony test (ENG-22).
- Facade Extension tłumaczy każdy tekst czytany przez człowieka w tej samej zmianie. Zob. [Lokalizacja](#lokalizacja).

### Gałęzie i historia

Twórz gałąź od `main` jako `feature/<number>-<name>`, z kolejnym numerem, którego nie używa żadna lokalna ani zdalna gałąź. `main` przyjmuje wyłącznie scalenia `--no-ff`, po przeglądzie, więc każdy pull request trafia tam jako commit scalający.

W Facade Framework i Facade Extension gałąź jest linią prostą ([historia](../../framework/islands/engineering.md#history)):

- Gałąź to `main`, a dalej po jednym commicie na każdą wyspę, którą zmienia: bez commitów scalających, bez commitów z niedokończoną pracą i bez pozostawionych `fixup!` w chwili scalenia (ENG-2). Wyspa (island) to część kodu z własnym interfejsem, wymieniona w architekturze każdego produktu ([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands)); zmiana jednej wyspy to jeden commit.
- W `framework/` każdy commit się buduje, a Cargo pozostawia `Cargo.lock` bez zmian (ENG-3). Gdy pull request zmienia `framework/`, CI buduje każdy jego commit.
- W odpowiedzi na przegląd dodaj commit `fixup! <title of the commit it fixes>`, a przed scaleniem połącz commity fixup poleceniem `git rebase --autosquash <base>`.

### Opisy commitów

Opisy commitów pisze się po angielsku. W Facade Framework i Facade Extension tytuł ma postać `<crate or module>: <what it does>`, na przykład `daemon: …`, `panel: …`, `extension tests: …` lub `docs/extension: …`. Treść mówi, za co odpowiada zmieniona część, jak jest podzielona i jakie zachowanie się zmieniło, oraz cytuje identyfikatory reguł. Tak jak kod i jego komentarze, opis mówi, co robi kod: bez słów opisujących proces, takich jak island, freeze, spec czy step, i bez linków do plików z planami (ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

Ten przykład pokazuje tylko formę; nie jest to prawdziwa zmiana.

## Pull requesty

- Otwórz pull request do `main` i podaj:
  - co się zmienia i dlaczego oraz identyfikatory reguł, które realizuje lub zmienia;
  - które kontrole zostały uruchomione, wraz z ich wynikami, a których nie dało się uruchomić, na przykład zestawu testów integracyjnych w systemie operacyjnym, którego nie masz.
- CI uruchamia się zależnie od ścieżek, które zmienia pull request: `Framework checks` dla `framework/`; `Extension checks` dla `extension/`, `framework/` i `docs/extension/`; `Extension Remote SSH` dla kodu Facade Extension i Facade Framework; oraz `CI acceptance shadow` dla obu produktów, ich dokumentacji i `ci/`. Napraw to, co nie przechodzi.
- Nic nie trafia do `main` bez przeglądu. Właściciel scala każdy pull request i publikuje każde wydanie.

## Lokalizacja

- **Facade Extension** dostarcza każdy tekst czytany przez człowieka po angielsku i w jedenastu językach (`zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr` i `pl`), w tej samej zmianie co kod, który go wyświetla (DEV-18). Tekst przekazuj przez `vscode.l10n.t` lub `%key%` w manifeście, uruchom `node scripts/l10n.mjs export`, przetłumacz nowe teksty w `extension/l10n/` i uruchom `node scripts/l10n.mjs check` (DEV-19). Facade Framework, Facade Extension, CLI, YOLO i nazwy CLI pozostają nieprzetłumaczone (DEV-20).
- **Dokumenty repozytorium:** [docs/locales/](../README.md) zawiera tłumaczenia README, tego przewodnika i polityki bezpieczeństwa. Odzwierciedlają one pliki angielskie, które mają pierwszeństwo w razie rozbieżności.

## Licencja

Wnosząc wkład, zgadzasz się, że Twój wkład jest licencjonowany na warunkach [licencji MIT](../../../LICENSE.txt) projektu. Nie trzeba podpisywać umowy licencyjnej dla współtwórców ani dodawać wpisu sign-off.
