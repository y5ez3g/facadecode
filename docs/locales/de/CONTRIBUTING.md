# Zu Facade Code beitragen

> Dies ist eine Übersetzung von [CONTRIBUTING.md](../../../CONTRIBUTING.md). Wo die beiden voneinander abweichen, gilt die englische Datei.

Vielen Dank für Ihre Hilfe. Facade Code ist ein Multi-Agent-Orchestrator für VS Code: Es führt Agenten-CLIs wie Claude Code und Codex neben Ihrem Code aus und lässt sie zusammenarbeiten, über Fenster und Rechner hinweg. Es wird offen auf [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) als drei Produkte entwickelt:

| Produkt | Was es ist | Code |
| --- | --- | --- |
| Facade Framework | Führt die Agenten-CLIs auf Ihren Rechnern aus, mit `facade` für Menschen und Skripte und `facade-mcp` für Agenten und Apps | `framework/`, in Rust |
| Facade Extension | Bringt diese Agenten in VS Code: ein Panel mit den Agenten und ihren Terminals | `extension/`, in TypeScript |
| Facade IDE | Ein Fork von VS Code mit einer Workspace-Leiste für Projekte, Worktrees und Agententeams, als Vorschauversion | `ide/`, in TypeScript |

Dieser Leitfaden beschreibt, wie Sie einen Fehler melden oder eine Idee vorschlagen, wie Sie jedes Produkt bauen und testen und wie eine Änderung nach `main` gelangt. Melden Sie Sicherheitslücken vertraulich, wie [SECURITY.md](SECURITY.md) beschreibt. Coding-Agenten befolgen außerdem [AGENTS.md](../../../AGENTS.md).

## Fehler und Ideen

Issues sind für Fehler und Ideen da. Wie Facade Code funktioniert, erfahren Sie in der [README](README.md) und in der [Dokumentation](../../README.md); ein Fehler darin ist ebenso ein Fehler wie jeder andere.

Durchsuchen Sie zuerst die [vorhandenen Issues](https://github.com/y5ez3g/facadecode/issues) und eröffnen Sie dann eines mit der Vorlage Bug report oder Feature request. In Facade IDE öffnet Help > Report Issue (Hilfe > Problem melden) ein Issue, in dem Ihre Version bereits eingetragen ist.

Geben Sie bei einem Fehler an:

- was Sie getan haben, was Sie erwartet haben und was stattdessen passiert ist;
- welches Produkt in welcher Version, wie die Tabelle unten zeigt, und Ihr Betriebssystem;
- bei einem Problem mit einem Agenten: welche Agenten-CLI in welcher Version;
- etwaige Logzeilen, die das Problem zeigen, wobei Tokens, Schlüssel und andere private Angaben entfernt sind. Facade Framework legt seine Logs in `framework/logs/` in Ihrem Facade-Home ab; das ist `~/.facade`, sofern `FACADE_HOME` keinen anderen Ordner angibt.

| Produkt | Wo Sie die Version finden |
| --- | --- |
| Facade Framework | `facade --version` gibt `facade <build>` aus. Facade IDE installiert einen gleichnamigen Befehl; wo dieser in Ihrem PATH zuerst gefunden wird, erhalten Sie stattdessen die Release-Version der IDE und daneben die Version ihres VS Code. |
| Facade Extension | Die Version von Facade Code in der Ansicht Extensions (Erweiterungen) von VS Code |
| Facade IDE | Help > About (Hilfe > Info) |

Beschreiben Sie bei einer Idee, was Sie erreichen möchten, nicht nur die Änderung, die Ihnen vorschwebt.

Ein Problem in einer Agenten-CLI selbst, etwa in Claude Code oder Codex, ist Sache des Anbieters dieser CLI. Melden Sie es hier, wenn Facade Code eine CLI fehlerhaft startet, ausliest oder in sie tippt.

## Bauen und Testen

Jedes Produkt wird für sich gebaut, aus seinem eigenen Ordner. Die Tests von Facade Framework und Facade Extension sind isoliert; sie verwenden temporäre Facade-Homes und Editorprofile mit simulierten Agenten-CLIs und berühren daher nie Ihre eigenen Agenten, Ihren Editor oder Ihre CLI-Konten. Gehen Sie genauso vor, wenn Sie einen Build von Hand ausprobieren: Verwenden Sie ein temporäres Facade-Home, wie [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home) zeigt, und neue Ordner für den Editor.

### Facade Framework

Installieren Sie Rust mit [rustup](https://rustup.rs). In `framework/` installiert `rustup toolchain install` die Version, die `rust-toolchain.toml` festlegt. Unter Windows baut Rust mit der MSVC-Toolchain.

```sh
cd framework
cargo build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # unter Windows, in PowerShell: scripts\test-all.ps1
```

`scripts/test-all.sh` führt alle Tests in einem eigenen temporären Ordner aus und schlägt fehl, wenn ein Test fehlschlägt, in den Home-Ordner schreibt oder einen Prozess zurücklässt. [Framework-Tests](../../framework/quality/testing.md#commands) beschreibt die übrigen Prüfungen, etwa die Build-Prüfung für jeden Commit und den Stresstest.

### Facade Extension

Installieren Sie Node 24, die Version, die `extension/.nvmrc` nennt.

```sh
cd extension
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # unter Linux: xvfb-run -a npm run test:integration
```

`npm run package` übernimmt die Programme von Facade Framework aus dem Release, das `facadeFrameworkVersion` in `extension/package.json` nennt; wenn Ihre Änderung `framework/` berührt, setzen Sie `FACADE_FRAMEWORK_PROGRAMS=source`, um sie daraus zu bauen. Die Integrationssuite führt das offizielle VS Code aus, das `VSCODE_EXECUTABLE` nennt, mit eigenem Profil und simulierten CLIs. Setzen Sie diese Variable unter Linux und Windows; unter macOS ist die Standardinstallation die Vorgabe. [Extension-Tests](../../extension/quality/testing.md#commands) enthält die Details.

### Facade IDE

Installieren Sie Node 24, die Version, die `ide/.nvmrc` nennt; die Installation lehnt andere Hauptversionen ab.

```sh
cd ide
npm install
cp node_modules/@vscode/codicons/dist/codicon.ttf src/vs/base/browser/ui/codicons/codicon/
npm run gulp compile-extensions
npm run transpile-client
./scripts/code.sh --user-data-dir=<new folder> --extensions-dir=<new folder>
```

Die Schritte `cp` und `compile-extensions` sind nach der Installation einmal nötig: Ohne sie ist jedes Symbol ein leeres Kästchen, und die integrierten Erweiterungen lassen sich nicht aktivieren. Führen Sie vor einem Pull Request die Prüfungen und die Tests aus, die Ihre Änderung abdecken:

```sh
npm run valid-layers-check
npm run stylelint
npm run gulp -- hygiene
./scripts/test.sh --grep <pattern>
```

Unter Windows verwenden Sie `scripts\code.bat` mit denselben Flags sowie `scripts\test.bat`. [IDE-Entwicklung](../../ide/engineering.md#working-on-it) erklärt jeden Schritt, und [IDE-Release](../../ide/release.md) beschreibt, wie die Installationsprogramme gebaut werden.

### Dokumentation

Vom Stammverzeichnis des Repositorys aus prüft `python3 -B ci/check_docs.py` mit Python 3.12, ob jeder relative Link in der Dokumentation zu einer Datei führt und ob jede Regel-ID, die der Code zitiert, definiert ist. Eine reine Dokumentationsänderung durchläuft diese Prüfung, nicht die Testsuiten des Codes, es sei denn, sie ändert eine Seite, die Code liest: die API-Seiten von Daemon und Keeper in `docs/framework/spec/interfaces/`, die von den Protokolltests von Facade Framework geprüft werden, oder `docs/process/ci-acceptance.md`, die genau dem entsprechen muss, was `python3 -B ci/acceptance.py table` ausgibt. Unter Windows führen Sie anstelle von `python3` das `python` von Python 3.12 aus und erzeugen die Tabelle mit `python -X utf8 -B ci/acceptance.py table`.

## Änderungen vornehmen

### Bevor Sie beginnen

- **Verhalten beginnt mit seiner Spezifikation.** Eröffnen Sie zuerst ein Issue, um eine Verhaltensänderung zu besprechen, oder verweisen Sie auf die Regel, die die Änderung umsetzt. Facade Framework und Facade Extension spezifizieren ihr Verhalten als nummerierte Regeln wie `NET-12` oder `PICK-3` in [docs/framework/](../../framework/README.md) und [docs/extension/](../../extension/README.md). Die Features von Facade IDE sind in [docs/ide/](../../ide/) spezifiziert.
- **Veröffentlichte Schnittstellen und gespeicherte Daten brauchen zuerst die Freigabe durch den Inhaber des Repositorys.** Das betrifft die Protokolle von Daemon und Keeper, die Datenbank, IDs und die Dateien, die die Produkte speichern, wie das [Kompatibilitäts-Review](../../framework/islands/engineering.md#compatibility-contracts) festlegt (ENG-8).
- **README-Dateien brauchen zuerst die Freigabe durch den Inhaber**, bevor Sie eine davon anlegen, bearbeiten, löschen, übersetzen, umbenennen oder verschieben, wie die Regel [README-Freigabe](../../../AGENTS.md#readme-approval) besagt.
- **Upgrades von Abhängigkeiten stößt der Inhaber an.** Eine Änderung, die eine neue oder andere Abhängigkeit braucht, begründet das und bringt die zugehörige Lockfile-Änderung im selben Commit mit (DEV-6).
- **Halten Sie es einfach.** Reviews wenden die [Produktprinzipien](../../framework/islands/engineering.md#product-principles) des Inhabers an: Machen Sie zuerst den Normalfall exzellent; fügen Sie Komplexität nur wegen einer Sicherheitslücke oder wegen Datenverlust im Normalfall hinzu; bauen Sie die einfachste Version und optimieren Sie erst, wenn ein Stresstest fehlschlägt; schreiben Sie keinen Code und keinen Test für ein Problem, das niemand gesehen hat.

### Spezifikation, Code und Tests gemeinsam

- Ändern Sie zuerst die Regel, die für das Verhalten zuständig ist, dann die Seiten, die sie zitieren, dann den Code. Die Dokumente ändern sich in derselben Änderung wie der Code (ENG-10).
- Zitieren Sie die IDs der Regeln, die eine Änderung umsetzt oder ändert, in Code-Kommentaren, Testnamen und Commit-Nachrichten. Eine veröffentlichte ID wird nie wiederverwendet.
- Unit-Tests ändern sich mit dem Code, den sie abdecken, und der Fix eines aufgetretenen Fehlers kommt mit einem Test, der ohne ihn fehlschlägt (ENG-17, DEV-21). In Facade IDE landet jede Änderung mit Tests ([Entwicklungsregeln](../../ide/engineering.md#engineering-rules)). Führen Sie einen fehlschlagenden Test noch einmal allein aus, bevor Sie einen Schluss ziehen (ENG-22).
- Facade Extension übersetzt jeden Text, den eine Person liest, in derselben Änderung, und die Sprachpakete von Facade IDE lassen sich mit einem unübersetzten Text nicht bauen; siehe [Lokalisierung](#lokalisierung).

### Branches und Historie

Legen Sie Ihren Branch von `main` aus als `feature/<number>-<name>` an, mit der nächsten Nummer, die kein lokaler oder Remote-Branch verwendet. `main` nimmt nur `--no-ff`-Merges an, nach einem Review, sodass jeder Pull Request als Merge-Commit landet ([Branch-Disziplin](../../ide/engineering.md#branch-discipline)). Die Produkte unterscheiden sich darin, wie die eigenen Commits eines Branches aussehen.

In Facade Framework und Facade Extension ist ein Branch eine gerade Linie ([Historie](../../framework/islands/engineering.md#history)):

- Der Branch besteht aus `main` und danach einem Commit pro Insel, die er ändert: keine Merge-Commits, keine Work-in-Progress-Commits und kein verbliebenes `fixup!`, wenn er gemergt wird (ENG-2). Eine Insel (island) ist ein Teil des Codes mit eigener Schnittstelle, aufgeführt in der Architektur des jeweiligen Produkts ([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands)); eine Änderung an einer Insel ist ein Commit.
- In `framework/` lässt sich jeder Commit bauen, und Cargo lässt `Cargo.lock` unverändert (ENG-3). Die CI baut jeden Commit eines Pull Requests, der `framework/` ändert.
- Um auf ein Review zu antworten, fügen Sie einen Commit `fixup! <title of the commit it fixes>` hinzu und squashen Sie die Fixups vor dem Merge mit `git rebase --autosquash <base>`.

In Facade IDE arbeitet ein Branch mit Merges ([Branch-Disziplin](../../ide/engineering.md#branch-discipline)):

- Mergen, nie rebasen, damit die Historie zeigt, wo ein Feature begann und endete.
- Halten Sie die Dateien von Facade IDE beisammen und fügen Sie in den Dateien von VS Code optionale Hooks hinzu, statt ihre Logik umzuschreiben, damit das Mergen eines neueren VS Code aufwandsarm bleibt. Jedes Feature hat einen Schalter, und ausgeschaltet bedeutet unverändertes VS Code; die Ausnahme ist der Arbeitsbereich, der das Produkt ist. Der Umstieg auf ein neueres VS Code ist eine eigenständige Änderung mit Review, nie Teil eines Features.

Ein Branch darf `ide/` nicht zusammen mit `framework/` oder `extension/` ändern. Teilen Sie eine solche Änderung in einen Branch für `ide/` und einen Branch für den Rest auf, damit jeder seiner eigenen Regel folgt.

### Commit-Nachrichten

Commit-Nachrichten werden auf Englisch geschrieben. Für Facade Framework und Facade Extension lautet der Titel `<crate or module>: <what it does>`, etwa `daemon: …`, `panel: …`, `extension tests: …` oder `docs/extension: …`. Der Nachrichtentext sagt, wofür der geänderte Teil zuständig ist, wie er aufgeteilt ist und welches Verhalten sich geändert hat, und zitiert die Regel-IDs. Wie der Code und seine Kommentare sagt eine Nachricht, was der Code tut: keine Prozesswörter wie island, freeze, spec oder step und keine Links auf Planungsdateien (ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

Dieses Beispiel zeigt nur die Form; es ist keine echte Änderung.

## Pull Requests

- Öffnen Sie den Pull Request gegen `main` und geben Sie an:
  - was sich ändert und warum, sowie die IDs der Regeln, die er umsetzt oder ändert;
  - welche Prüfungen Sie ausgeführt haben, mit ihren Ergebnissen, und welche Sie nicht ausführen konnten, etwa die Integrationssuite auf einem Betriebssystem, das Sie nicht haben.
- Die CI läuft je nach den Pfaden, die ein Pull Request ändert: `Framework checks` für `framework/`; `Extension checks` für `extension/`, `framework/` und `docs/extension/`; `Extension Remote SSH` für den Code von Facade Extension und Facade Framework; und `CI acceptance shadow` für beide Produkte, ihre Dokumentation und `ci/`. Facade IDE hat keinen Pull-Request-Workflow; führen Sie seine Prüfungen also selbst aus. Beheben Sie, was fehlschlägt.
- Nichts gelangt ohne Review nach `main`. Der Inhaber mergt jeden Pull Request und erstellt jedes Release.

## Lokalisierung

- **Facade Extension** liefert jeden Text, den eine Person liest, auf Englisch und in elf Sprachen aus (`zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr` und `pl`), und zwar in derselben Änderung wie der Code, der ihn ausgibt (DEV-18). Geben Sie einen Text über `vscode.l10n.t` oder einen `%key%` im Manifest aus, führen Sie `node scripts/l10n.mjs export` aus, übersetzen Sie die neuen Texte in `extension/l10n/` und führen Sie `node scripts/l10n.mjs check` aus (DEV-19). Facade Framework, Facade Extension, CLI, YOLO und die Namen der CLIs bleiben unübersetzt (DEV-20).
- **Facade IDE** spricht dieselben elf Sprachen über integrierte Sprachpakete. Facades englische Texte stehen in `ide/locales/facade.i18n.en.json` und die Übersetzung jeder Sprache in `ide/locales/<folder>/facade.i18n.json`; `node build/lib/facade/checkTranslations.ts`, in `ide/` ausgeführt, prüft sie, wie [IDE-Lokalisierung](../../ide/localization.md) beschreibt.
- **Repository-Dokumente:** [docs/locales/](../README.md) enthält Übersetzungen der README, dieses Leitfadens und der Sicherheitsrichtlinie. Diese folgen den englischen Dateien, die gelten, wo die beiden voneinander abweichen.

## Lizenz

Indem Sie beitragen, stimmen Sie zu, dass Ihre Beiträge unter der [MIT-Lizenz](../../../LICENSE.txt) des Projekts lizenziert werden. Es gibt keine Lizenzvereinbarung für Mitwirkende, die Sie unterzeichnen müssten, und kein Sign-off, das Sie hinzufügen müssten.
