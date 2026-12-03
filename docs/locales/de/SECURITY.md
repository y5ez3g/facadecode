# Sicherheitsrichtlinie

> Dies ist eine Übersetzung von [SECURITY.md](../../../SECURITY.md). Wo die beiden voneinander abweichen, gilt die englische Datei.

Diese Richtlinie erklärt, was in Facade Code als Sicherheitslücke gilt, wie Sie eine solche melden und wie wir darauf reagieren. Wir entwickeln Facade Framework, Facade Extension und Facade IDE öffentlich auf [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

**Bitte melden Sie Sicherheitslücken nicht über öffentliche Issues oder Pull Requests.** Melden Sie sie vertraulich, wie unter [Eine Sicherheitslücke melden](#eine-sicherheitslücke-melden) beschrieben.

## Geltungsbereich

Diese Richtlinie umfasst die Produkte von Facade Code, so wie dieses Repository sie baut und veröffentlicht:

- Facade Framework: die Programme `facade` und `facade-mcp`, die von ihnen ausgeführten Dienste und ihre Installationsskripte;
- Facade Extension: die Workspace-Erweiterung und ihre Window Component (Facade Code: Fensterkomponente), auf VS Code Marketplace, Open VSX und GitHub Releases;
- Facade IDE, einschließlich des mitgelieferten Codes von VS Code;
- die Workflows, die sie bauen, signieren und veröffentlichen, und den Release-Mirror, der `facadecode.com/install.sh`, `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt` und die Dateien unter `facadecode.com/releases/` ausliefert.

Der übrige Teil der Website facadecode.com liegt außerhalb des Geltungsbereichs.

Melden Sie alles, was jemandem ermöglicht, etwas zu tun, was laut den Spezifikationen der Produkte nicht möglich sein darf, angefangen beim [Sicherheitsmodell](../../framework/spec/security.md) von Facade Framework. Zum Beispiel:

- ein anderer OS-Benutzer erreicht Ihre Facade-Dienste, deren Socket oder Pipe oder die Run-Dateien Ihrer Agenten;
- ein Agent, ein Guest oder ein anderer MCP-Client tritt als ein anderer Agent auf oder erreicht bei ausgeschaltetem YOLO über die Facade-Tools Agenten außerhalb seines Erstellungsbaums;
- ein Run-Token oder andere Zugangsdaten werden dort gespeichert oder angezeigt, wo sie laut Sicherheitsmodell nie stehen dürfen, etwa im Datenspeicher, in Starthinweisen oder in Logs;
- `facade machine` fügt eine nicht von Facade selbst stammende Zeile in `authorized_keys` hinzu oder entfernt sie;
- das Panel von Facade Extension zeigt Texte aus einer CLI, von einem Agenten oder aus einem Ordner als HTML oder Befehlslink statt als reinen Text an oder lädt etwas anderes als seine eigenen gebündelten Dateien;
- Facade Extension sendet Daten auf anderem Weg als über Facade Framework von Ihrem Rechner;
- eine veröffentlichte Datei weicht von der ab, die der Release-Workflow gebaut und geprüft hat.

Folgendes ist dokumentiertes Design, keine Sicherheitslücke, wie die Abschnitte [Nicht umgesetzt](../../framework/spec/security.md#not-done) und [Warum es so funktioniert](../../framework/spec/security.md#why-it-works-this-way) des Sicherheitsmodells erklären:

- **YOLO, standardmäßig an.** Agenten laufen ohne die Bestätigungsabfragen ihrer CLIs, und jeder Agent kann jeden verwalteten Agenten, den Facade Code erreicht, finden, anschreiben, stoppen, auslesen und in sein Terminal tippen. So arbeiten Agenten zusammen. Schalten Sie `yolo` in der `facade.json` Ihres Facade-Homes aus, um die eigenen Bestätigungsabfragen und die Sandbox jeder CLI beizubehalten und jeden Agenten auf seinen eigenen Erstellungsbaum zu beschränken.
- **Ausgeschaltetes YOLO ist keine Sandbox.** Es beschränkt die Facade-Tools. Eine CLI, die Befehle ausführen kann, kann weiterhin `facade` ausführen, das in Ihrem Namen handelt.
- **Code, der als Ihr OS-Benutzer läuft.** Der OS-Benutzer ist die Grenze: Jeder Prozess, der unter Ihrem Benutzerkonto läuft, kann die Dienste von Facade öffnen und die Run-Dateien von Facade lesen.
- **Verbundene Rechner.** Rechner, die Sie verbinden, vertrauen einander so vollständig, wie es ihre SSH-Anmeldungen tun, und der Schlüssel, den `facade machine add` installiert, erlaubt eine vollständige Anmeldung.
- **Software von Drittanbietern.** Agenten-CLIs wie Claude Code und Codex, VS Code, andere Erweiterungen und Abhängigkeiten liegen in der Verantwortung ihrer Anbieter: Melden Sie ein Problem darin dem Anbieter. Melden Sie es hier, wenn Facade Code es ausnutzbar macht oder eine betroffene Version ausliefert.

Bekannte, aber noch nicht entschiedene Schwachstellen sind im Abschnitt [Inkonsistenzen und offene Fragen](../../framework/spec/security.md#inconsistencies-and-open-questions) des Sicherheitsmodells aufgeführt, etwa Run-Tokens in Befehlszeilen. Melden Sie eine davon, wenn Sie mehr zeigen können, als dort aufgeführt ist.

## Unterstützte Versionen

Sicherheitsfixes erscheinen in einem neuen Release jedes betroffenen Produkts. Nur das neueste stabile Release wird unterstützt; ein Pre-Release auf GitHub ist ein Kandidat zum Testen.

| Produkt | Unterstützt | Wo es veröffentlicht wird |
| --- | --- | --- |
| Facade Framework | das neueste stabile Release | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), auch über sein Installationsskript |
| Facade Extension | das neueste stabile Release | VS Code Marketplace, Open VSX und GitHub Releases |
| Facade IDE (Vorschau) | das neueste stabile Release | GitHub Releases |

Jedes Paket von Facade Extension enthält das Release von Facade Framework, das in seinem Manifest angegeben ist; Nutzer von Facade Extension erhalten einen Fix für Facade Framework daher mit einem neuen Release von Facade Extension.

## Eine Sicherheitslücke melden

Melden Sie die Sicherheitslücke vertraulich über GitHub: Öffnen Sie das [Formular zur Meldung von Sicherheitslücken](https://github.com/y5ez3g/facadecode/security/advisories/new) des Repositorys, oder wählen Sie **Report a vulnerability** auf seiner Seite [Security Advisories](https://github.com/y5ez3g/facadecode/security/advisories). Nur Sie, der Inhaber des Repositorys und die Personen, die der Inhaber um Hilfe bittet, können die Meldung lesen.

Geben Sie nach Möglichkeit Folgendes an:

- Produkt und Version, ermittelt wie unter [Fehler und Ideen](CONTRIBUTING.md#fehler-und-ideen) gezeigt, und Ihr Betriebssystem;
- was ein Angreifer tun kann und was er zuvor benötigt, etwa Zugriff auf Ihren Rechner oder Ihr OS-Konto;
- wie sich die Sicherheitslücke möglichst knapp reproduzieren lässt, mit einem Proof of Concept, falls Sie einen haben;
- die Einstellungen, von denen sie abhängt, etwa ob YOLO aktiviert ist, welche Agenten-CLIs laufen und welche Rechner verbunden sind;
- bei einer verwundbaren Abhängigkeit oder bei Code aus VS Code: welches Release den verwundbaren Teil ausliefert und wie Facade Code ihn erreicht.

Lassen Sie echte Tokens, Schlüssel und Daten anderer Personen weg.

## Wie es weitergeht

1. **Sie erhalten eine erste Antwort** innerhalb von 7 Tagen in der Meldung. Wenn Sie bis dahin nichts hören, kommentieren Sie die Meldung erneut; bleibt auch das unbeantwortet, eröffnen Sie ein Issue mit dem Hinweis, dass eine Meldung auf eine Antwort wartet, und lassen Sie darin alle Details der Sicherheitslücke weg.
2. **Der Inhaber bewertet die Meldung** gemeinsam mit Ihnen: ob es sich um eine Sicherheitslücke handelt, wie schwerwiegend sie ist und welche Versionen sie betrifft. Wenn es keine Sicherheitslücke ist, erfahren Sie, warum.
3. **Der Fix wird vertraulich vorbereitet** und in einer neuen Version jedes betroffenen Produkts veröffentlicht. Ziel ist ein Release innerhalb von 90 Tagen nach Ihrer Meldung.
4. **Fix und Advisory werden gemeinsam veröffentlicht**, sobald ein Release den Fix enthält. Siehe [Offenlegung und Advisories](#offenlegung-und-advisories).

## Offenlegung und Advisories

Facade Code folgt der koordinierten Offenlegung: Bitte halten Sie die Sicherheitslücke vertraulich, bis ihr Advisory veröffentlicht ist. Wenn kein Release sie innerhalb von 90 Tagen nach Ihrer Meldung behebt, vereinbart der Inhaber mit Ihnen ein Veröffentlichungsdatum.

Das Advisory nennt die betroffenen und die korrigierten Versionen sowie, falls zutreffend, eine CVE-ID, die der Inhaber bei GitHub beantragt, einer CVE Numbering Authority. Veröffentlichte Advisories stehen auf der Seite [Security Advisories](https://github.com/y5ez3g/facadecode/security/advisories) des Repositorys, und die Release Notes führen Sicherheitsfixes zuerst auf.

## Safe-Harbor-Regelung

Wenn Sie eine Sicherheitslücke im Rahmen dieser Richtlinie in gutem Glauben untersuchen und melden, wird der Inhaber deswegen keine rechtlichen Schritte gegen Sie einleiten. In gutem Glauben heißt, dass Sie:

- nur auf Rechnern, Konten und Agenten testen, die Ihnen gehören oder die Sie verwenden dürfen;
- Ihre Experimente in einem temporären Facade-Home durchführen, nie gegen Agenten, Rechner oder Daten anderer Personen;
- aufhören, sobald Sie die Sicherheitslücke nachgewiesen haben, und nichts behalten, worauf Sie gestoßen sind und was Ihnen nicht gehört;
- die Sicherheitslücke vertraulich halten, bis ihr Advisory veröffentlicht ist oder das vereinbarte Datum erreicht ist.

## Namensnennung

Das Advisory nennt Sie als meldende Person, es sei denn, Sie bitten darum, nicht genannt zu werden.
