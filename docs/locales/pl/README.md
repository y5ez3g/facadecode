<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**Orkiestrator wielu agentów dla VS Code.**

Uruchamiaj CLI poszczególnych agentów, edytuj kod i przeglądaj zmiany w tym samym oknie IDE. Korzystaj z własnych kont i planów subskrypcji oraz pozwól agentom współpracować między oknami i maszynami.

[![Witryna: facadecode.com](https://img.shields.io/badge/Witryna-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: zainstaluj](https://img.shields.io/badge/VS%20Code%20Marketplace-zainstaluj-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: zainstaluj](https://img.shields.io/badge/Open%20VSX-zainstaluj-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Wydania: pobierz IDE](https://img.shields.io/badge/Wydania-pobierz%20IDE-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Zgłoszenia: zgłoś błąd](https://img.shields.io/badge/Zg%C5%82oszenia-zg%C5%82o%C5%9B%20b%C5%82%C4%85d-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · **Polski**

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![Obejrzyj 2-minutowe demo na facadecode.com](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## Instalacja

```sh
code --install-extension facade.facadecode
```

Możesz też zainstalować **Facade Code** z [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) lub [Open VSX](https://open-vsx.org/extension/facade/facadecode). Użyj wersji desktopowej VS Code. Pakiety dla systemów macOS, Linux i Windows są dostępne w wersjach x64 i arm64.

Rozszerzenie zawiera Facade Framework. Zainstaluj odpowiednie CLI na maszynie, na której będzie działać agent, i zaloguj się na niej, jeśli CLI tego wymaga. Zobacz [obsługiwane typy CLI](../../../extension/README.md#supported-agent-clis).

> **Jeśli CLI na to pozwala, agenci domyślnie działają bez monitów o zatwierdzenie.** Wyłącz `yolo` na maszynie agenta, aby korzystać z mechanizmu zatwierdzania i izolacji danego CLI. Przy każdym uruchomieniu lub wznowieniu odczytywane jest bieżące ustawienie. Zobacz [instrukcję instalacji rozszerzenia](../../../extension/README.md#install).

## Agent Panel

**Kod i agenci w jednym oknie.**

Facade Code uruchamia CLI każdego agenta w karcie terminala obok plików. Agent korzysta z narzędzi i konta swojego CLI. Panel pokazuje działających agentów zarządzanych przez Facade Code, którzy spełniają kryteria bieżącego filtra.

- **Otwórz terminal z karty agenta.** Po zamknięciu karty terminala agent nadal działa. Zamknięcie przypiętej karty usuwa też Pin agenta z tego obszaru roboczego. Wybierz kartę agenta, aby ponownie otworzyć terminal.
- **Sprawdź stan agenta.** Karty pokazują aktywność, prośby o interwencję, błędy lub ostatnie dane wejściowe. W szczegółach znajdziesz nazwę sesji lub tytuł terminala, identyfikator agenta, czas uruchomienia i lokalizację. Agenci nadal działają po przeładowaniu okna.
- **Wybierz folder lub drzewo robocze.** Uruchom agenta w wybranym folderze lub utwórz drzewo robocze Git, aby odseparować zmiany. Przypnij agenta przez **Pin**, aby przy następnym otwarciu obszaru roboczego ponownie otworzyć terminal lub spróbować przywrócić sesję. Pin bez zapisanej sesji może uruchomić nowego agenta z użyciem bieżącego wpisu CLI. Aby kontynuować zapisaną sesję, wybierz **Resume Agent...**. Zobacz [działanie Pin i Resume](../../../extension/GUIDE.md#resume-and-pin).

## Agent Use

**Deleguj zadania i pozwól agentom współpracować.**

Gdy obsługiwane CLI połączy się z narzędziami MCP Facade, agent może uruchamiać nowych agentów. W ramach swojego zasięgu może też wyszukiwać i zatrzymywać agentów, wymieniać wiadomości, odczytywać zawartość terminala, wpisywać tekst i naciskać klawisze.

- **Uruchamiaj agentów.** Poproś agenta o wybranie skonfigurowanego CLI, dostępnej maszyny oraz folderu lub nowego drzewa roboczego dla kolejnego agenta. Może też przekazać mu pierwsze zadanie.
- **Wysyłaj wiadomości.** Facade Code wkleja całą wiadomość za jednym razem. Gdy niewysłany tekst lub pytanie blokuje pole wejściowe, czeka na możliwość wysłania wiadomości i zgłasza niepowodzenie, jeśli nie może jej wysłać. W terminalu użyj `facade send`, aby wysłać wiadomość i opcjonalnie poczekać na odpowiedź.
- **Pomagaj czekającym agentom.** Możesz odczytać terminal lub wpisać odpowiedź. Gdy agent potomny przez 30 sekund czeka na rozpoznany rodzaj danych wejściowych lub pozostaje w stanie błędu, Facade Code powiadamia agenta, który go uruchomił.

## Agent Mesh

**Łącz agentów działających w różnych oknach i na różnych maszynach.**

Okna korzystające z tego samego katalogu Facade odczytują z Framework te same dane agentów. Aby współpracować z agentami na innej maszynie, połącz się z nią przez **Zarządzaj maszynami...**.

- **Pracuj w wielu oknach.** Domyślny filtr **Automatycznie** pokazuje agentów powiązanych z bieżącym obszarem roboczym. **Wszyscy** pokazuje działających agentów zarządzanych przez Facade Code na dostępnych maszynach. Gdy `yolo` jest włączone, agent może korzystać z narzędzi Facade wobec wszystkich agentów dostępnych dla jego instancji Framework. Po wyłączeniu `yolo` ma dostęp tylko do własnego drzewa agentów.
- **Korzystaj ze zdalnego obszaru roboczego.** W oknie [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh) rozszerzenie działa na hoście SSH i używa jego plików, narzędzi i kont. Aby sięgnąć do innej maszyny, nawiąż połączenie w Facade z hosta obszaru roboczego. Na maszynie docelowej można uruchomić Facade Framework i wybrane CLI bez VS Code. Zobacz [łączenie z inną maszyną](../../../extension/GUIDE.md#machines-and-remote-windows).
- **Koordynacja z telefonu.** Połącz aplikację mobilną Claude z sesją Claude Code na komputerze za pomocą [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control). Ta sesja może koordynować innych agentów przez Facade Code i przekazywać raporty z postępów na Twój telefon.

<sub>Remote Control wymaga obsługiwanej wersji Claude Code, odpowiedniej subskrypcji i logowania z pełnymi uprawnieniami. Zobacz [wymagania konfiguracyjne](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Facade Code IDE (Preview)

**Wiele projektów. Jedno okno.**

Organizuj projekty, drzewa robocze funkcji i zespoły agentów na dedykowanym pasku obszaru roboczego. Przełączaj się między projektami z odpowiednimi plikami i terminalami, podczas gdy agenci kontynuują pracę w tle.

Pobierz wersję zapoznawczą IDE: [macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [Wszystkie wydania](https://github.com/y5ez3g/facadecode/releases)

IDE to fork programu VS Code, który instaluje się obok Twojego obecnego edytora i niczego z nim nie współdzieli: ustawienia, rozszerzenia i polecenie `facade` są całkowicie niezależne. Rozszerzenia pochodzą z [Open VSX](https://open-vsx.org); niektóre własnościowe rozszerzenia firmy Microsoft, takie jak Remote Development czy C/C++, działają wyłącznie w oficjalnych kompilacjach Microsoft. Architektura i specyfikacje znajdują się w [`docs/ide/`](../../ide/).

## Kompilacja ze źródeł

- **Rozszerzenie:** Przekaż [`extension/AGENTS.md`](../../../extension/AGENTS.md) swojemu agentowi kodującemu, aby zbudować pakiet.
- **IDE:** Przekaż [`docs/ide/RELEASE.md`](../../ide/release.md) swojemu agentowi kodującemu, aby zbudować aplikację.

Wytyczne dotyczące wnoszenia wkładu i dyscypliny gałęzi znajdują się w [`CONTRIBUTING.md`](CONTRIBUTING.md) oraz [`docs/ide/ENGINEERING.md`](../../ide/engineering.md).

## Opinie i wsparcie

- **Błędy i pomysły:** [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) lub **Pomoc > Zgłoś problem** w IDE.
- **Luki bezpieczeństwa:** Prosimy zgłaszać poufnie zgodnie z wytycznymi w [`SECURITY.md`](SECURITY.md).

## Licencja

Licencja MIT. Zobacz [`LICENSE.txt`](../../../LICENSE.txt). IDE jest forkiem VS Code i zachowuje jego notę licencyjną MIT w pliku [`ide/LICENSE.txt`](../../../ide/LICENSE.txt).

<sub>Facade Code jest niezależnym produktem i nie jest powiązany, wspierany ani sponsorowany przez dostawców prezentowanych narzędzi innych firm. Wszystkie znaki towarowe i logo innych firm należą do ich odpowiednich właścicieli.</sub>
