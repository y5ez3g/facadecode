<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**Der Multi-Agent-Orchestrator für VS Code.**

Starten Sie Agenten über ihre jeweilige CLI, bearbeiten Sie Code und prüfen Sie Änderungen im selben IDE-Fenster. Nutzen Sie Ihre eigenen Konten und Abonnements, und lassen Sie Agenten über Fenster und Rechner hinweg zusammenarbeiten.

[![Website: facadecode.com](https://img.shields.io/badge/Website-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: installieren](https://img.shields.io/badge/VS%20Code%20Marketplace-installieren-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: installieren](https://img.shields.io/badge/Open%20VSX-installieren-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: IDE herunterladen](https://img.shields.io/badge/Releases-IDE%20herunterladen-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: Fehler melden](https://img.shields.io/badge/Issues-Fehler%20melden-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · **Deutsch** · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![Sehen Sie sich die 2-minütige Demo auf facadecode.com an](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## Installation

```sh
code --install-extension facade.facadecode
```

Alternativ können Sie **Facade Code** über den [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) oder [Open VSX](https://open-vsx.org/extension/facade/facadecode) installieren. Verwenden Sie die Desktop-Version von VS Code. Für macOS, Linux und Windows stehen jeweils Pakete für x64 und arm64 bereit.

Facade Framework ist in der Erweiterung enthalten. Installieren Sie die gewünschte CLI auf dem Rechner, auf dem der Agent laufen soll, und melden Sie sich dort bei Bedarf an. Die [Übersicht der unterstützten CLI-Typen](../../../extension/README.md#supported-agent-clis) nennt die verfügbaren Optionen.

> **Wenn die CLI es zulässt, laufen Agenten standardmäßig ohne Bestätigungsabfragen.** Deaktivieren Sie `yolo` auf dem Rechner, auf dem der Agent läuft, um die Freigabeabfragen und die Sandbox der CLI zu verwenden. Bei jedem Start und jeder Wiederaufnahme gilt die aktuelle Einstellung. Siehe [Installation der Erweiterung](../../../extension/README.md#install).

## Agent Panel

**Code und Agenten im selben Fenster.**

Facade Code führt die CLI des jeweiligen Agenten in einem Terminal-Tab neben Ihren Dateien aus. Der Agent nutzt die Werkzeuge und das Konto seiner CLI. Das Panel zeigt die laufenden, von Facade Code verwalteten Agenten, auf die der aktuelle Filter zutrifft.

- **Terminal über die Karte öffnen.** Wenn Sie den Terminal-Tab schließen, läuft der Agent weiter. Beim Schließen eines angehefteten Tabs wird auch dessen Pin im Arbeitsbereich entfernt. Über die Karte können Sie das Terminal wieder öffnen.
- **Status eines Agenten prüfen.** Karten zeigen Aktivitäten, nötige Eingriffe, Fehler oder die letzte Eingabe. In den Details stehen der Sitzungsname oder Terminaltitel, die Agentenreferenz, die Startzeit und der Arbeitsort. Beim Neuladen des Fensters laufen die Agenten weiter.
- **Ordner und Worktrees wählen.** Starten Sie einen Agenten in einem Ordner Ihrer Wahl oder erstellen Sie einen Git-Worktree, um Änderungen getrennt zu halten. Wenn Sie einen Agenten per **Pin** anheften, kann Facade Code beim nächsten Öffnen des Arbeitsbereichs sein Terminal erneut öffnen oder versuchen, seine Sitzung wiederherzustellen. Ein Pin ohne gespeicherte Sitzung kann einen neuen Agenten mit dem aktuellen CLI-Eintrag starten. Über **Resume Agent...** können Sie eine gespeicherte Sitzung fortsetzen. Siehe [Verhalten von Pin und Resume](../../../extension/GUIDE.md#resume-and-pin).

## Agent Use

**Agenten mit Aufgaben betrauen und zusammenarbeiten lassen.**

Wenn eine unterstützte CLI mit den MCP-Tools von Facade verbunden ist, kann ein Agent neue Agenten starten. Innerhalb seiner Reichweite kann er laufende Agenten suchen, stoppen, ihnen Nachrichten senden, ihren Terminalinhalt lesen sowie Text und Tasten eingeben.

- **Agenten starten.** Lassen Sie einen Agenten eine konfigurierte CLI, einen erreichbaren Rechner und einen Ordner oder neuen Worktree für einen weiteren Agenten wählen. Anschließend kann er ihm die erste Aufgabe geben.
- **Nachrichten senden.** Facade Code fügt die Nachricht als einen zusammenhängenden Text ein. Solange eine ungesendete Eingabe oder eine offene Abfrage das Eingabefeld blockiert, wartet Facade Code. Lässt sich die Nachricht nicht senden, meldet Facade Code den Fehler. Im Terminal können Sie mit `facade send` Nachrichten verschicken und bei Bedarf auf die zugehörige Antwort warten.
- **Wartenden Agenten helfen.** Lesen Sie den Terminalinhalt oder geben Sie eine Antwort ein. Wartet ein Unteragent 30 Sekunden auf eine erkannte Eingabeart oder bleibt er so lange im Fehlerzustand, benachrichtigt Facade Code den Agenten, der ihn gestartet hat.

## Agent Mesh

**Agenten über Fenster und Rechner hinweg zusammenarbeiten lassen.**

Fenster mit demselben Facade-Home greifen auf dieselben Agentendaten in Framework zu. Verbinden Sie einen anderen Rechner über **Maschinen verwalten...**, um mit seinen Agenten zu arbeiten.

- **Fensterübergreifend arbeiten.** Mit dem Standardfilter **Automatisch** sehen Sie die Agenten des aktuellen Arbeitsbereichs. **Alle** zeigt laufende, verwaltete Agenten auf erreichbaren Rechnern. Bei aktiviertem `yolo` kann ein Agent auf alle Agenten zugreifen, die sein Framework erreicht. Bei deaktiviertem `yolo` ist der Zugriff auf den eigenen Agentenbaum begrenzt.
- **Einen Remote-Arbeitsbereich verwenden.** In einem Fenster von [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh) läuft die Arbeitsbereichserweiterung auf dem SSH-Host, mit dessen Dateien, Tools und Konten. Stellen Sie Verbindungen zu anderen Rechnern vom Arbeitsbereichshost aus her. Der Zielrechner kann Facade Framework und die gewünschte CLI ohne VS Code ausführen. Siehe [Rechner verbinden](../../../extension/GUIDE.md#machines-and-remote-windows).
- **Vom Smartphone aus koordinieren.** Verbinden Sie die mobile Claude-App über [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control) mit einer Claude Code-Sitzung auf Ihrem Computer. Diese Sitzung kann andere Agenten über Facade Code koordinieren und den Fortschritt direkt an Ihr Telefon melden.

<sub>Remote Control erfordert eine unterstützte Version von Claude Code, ein geeignetes Abonnement und eine Anmeldung mit vollem Berechtigungsumfang. Siehe [Einrichtungsvoraussetzungen](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Facade Code IDE (Preview)

**Mehrere Projekte. Ein einziges Fenster.**

Organisieren Sie Projekte, Feature-Worktrees und Agententeams in einer speziellen Workspace-Leiste. Wechseln Sie zwischen Projekten mit den jeweils zugehörigen Dateien und Terminals, während die Agenten im Hintergrund weiterarbeiten.

Laden Sie die Vorschau-Version der IDE herunter: [macOS (Apple Silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [Alle Versionen](https://github.com/y5ez3g/facadecode/releases)

Die IDE ist ein Fork von VS Code, der neben Ihrem vorhandenen Editor installiert wird und nichts mit ihm teilt: Einstellungen, Erweiterungen und der Befehl `facade` sind vollständig voneinander getrennt. Die Erweiterungen stammen von [Open VSX](https://open-vsx.org); einige proprietäre Microsoft-Erweiterungen wie Remote Development und C/C++ laufen ausschließlich in offiziellen Microsoft-Builds. Architektur und Spezifikationen finden sich unter [`docs/ide/`](../../ide/).

## Aus dem Quellcode kompilieren

- **Erweiterung:** Übergeben Sie [`extension/AGENTS.md`](../../../extension/AGENTS.md) an Ihren Coding-Agenten, um das Paket zu kompilieren.
- **IDE:** Übergeben Sie [`docs/ide/RELEASE.md`](../../ide/release.md) an Ihren Coding-Agenten, um die Anwendung zu kompilieren.

Informationen zu Beitragsrichtlinien und Branch-Disziplin finden Sie unter [`CONTRIBUTING.md`](CONTRIBUTING.md) und [`docs/ide/ENGINEERING.md`](../../ide/engineering.md).

## Feedback

- **Fehler und Ideen**: [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) oder **Hilfe > Problem melden** in der IDE.
- **Sicherheitslücken**: Bitte vertraulich gemäß [`SECURITY.md`](SECURITY.md) melden.

## Lizenz

MIT. Siehe [`LICENSE.txt`](../../../LICENSE.txt). Die IDE ist ein Fork von VS Code und enthält dessen MIT-Lizenzhinweis in [`ide/LICENSE.txt`](../../../ide/LICENSE.txt).

<sub>Facade Code ist ein unabhängiges Produkt und steht in keiner Verbindung zu den Anbietern der dargestellten Drittanbieter-Tools, wird von diesen nicht unterstützt oder gesponsert. Alle Marken und Logos Dritter gehören ihren jeweiligen Eigentümern.</sub>
