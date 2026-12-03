# Contribuer à Facade Code

> Ceci est une traduction de [CONTRIBUTING.md](../../../CONTRIBUTING.md). En cas de divergence entre les deux, le fichier anglais fait foi.

Merci de votre aide. Facade Code est un orchestrateur multi-agents pour VS Code : il exécute des CLI d'agents comme Claude Code et Codex aux côtés de votre code et leur permet de travailler ensemble, entre fenêtres et machines. Il est développé ouvertement sur [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode), sous la forme de trois produits :

| Produit | Ce que c'est | Code |
| --- | --- | --- |
| Facade Framework | Exécute les CLI d'agents sur vos machines, avec `facade` pour les personnes et les scripts, et `facade-mcp` pour les agents et les applications | `framework/`, en Rust |
| Facade Extension | Amène ces agents dans VS Code : un panneau d'agents et leurs terminaux | `extension/`, en TypeScript |
| Facade IDE | Un fork de VS Code doté d'une barre des espaces de travail pour les projets, les worktrees et les équipes d'agents, en préversion | `ide/`, en TypeScript |

Ce guide explique comment signaler un bug ou proposer une idée, comment compiler et tester chaque produit, et comment une modification arrive sur `main`. Signalez les vulnérabilités de sécurité en privé, comme l'indique [SECURITY.md](SECURITY.md). Les agents de code suivent également [AGENTS.md](../../../AGENTS.md).

## Bugs et idées

Les issues sont destinées aux bugs et aux idées. Pour comprendre le fonctionnement de Facade Code, lisez le [README](README.md) et la [documentation](../../README.md) ; une erreur dans ces documents est un bug comme un autre.

Cherchez d'abord parmi les [issues existantes](https://github.com/y5ez3g/facadecode/issues), puis ouvrez-en une avec le modèle Bug report ou Feature request. Dans Facade IDE, Help > Report Issue (Aide > Signaler un problème) en ouvre une avec votre version déjà renseignée.

Pour un bug, indiquez :

- ce que vous avez fait, ce que vous attendiez et ce qui s'est passé à la place ;
- quel produit et quelle version, comme le montre le tableau ci-dessous, et votre système d'exploitation ;
- pour un problème d'agent, quelle CLI d'agent et quelle version ;
- les éventuelles lignes de journal qui montrent le problème, après en avoir retiré les jetons, les clés et les autres informations privées. Facade Framework conserve ses journaux dans `framework/logs/` à l'intérieur de votre Facade home, qui est `~/.facade` sauf si `FACADE_HOME` désigne un autre dossier.

| Produit | Où trouver sa version |
| --- | --- |
| Facade Framework | `facade --version`, qui affiche `facade <build>`. Facade IDE installe une commande du même nom ; lorsqu'elle apparaît en premier dans votre PATH, vous obtenez à la place le numéro de version de l'IDE, accompagné de sa version de VS Code. |
| Facade Extension | La version de Facade Code dans la vue Extensions de VS Code |
| Facade IDE | Help > About (Aide > À propos) |

Pour une idée, dites ce que vous voulez accomplir, pas seulement la modification que vous avez en tête.

Un problème propre à une CLI d'agent, comme Claude Code ou Codex, relève du fournisseur de cette CLI. Signalez-le ici lorsque Facade Code démarre une CLI, la lit ou y saisit du texte de manière incorrecte.

## Compiler et tester

Chaque produit se compile indépendamment, depuis son dossier. Les tests de Facade Framework et de Facade Extension sont isolés : ils utilisent des Facade homes et des profils d'éditeur temporaires, avec des CLI d'agents factices, de sorte qu'ils ne touchent jamais à vos propres agents, à votre éditeur ni à vos comptes de CLI. Faites de même lorsque vous essayez une build à la main : utilisez un Facade home temporaire, comme le montre [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home), et de nouveaux dossiers d'éditeur.

### Facade Framework

Installez Rust avec [rustup](https://rustup.rs). Dans `framework/`, `rustup toolchain install` installe la version que fixe `rust-toolchain.toml`. Sous Windows, la compilation Rust utilise la chaîne d'outils MSVC.

```sh
cd framework
cargo build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # sous Windows, dans PowerShell : scripts\test-all.ps1
```

`scripts/test-all.sh` exécute tous les tests dans son propre dossier temporaire, et échoue lorsqu'un test échoue, écrit dans le dossier personnel ou laisse un processus derrière lui. [Tests de Facade Framework](../../framework/quality/testing.md#commands) présente les autres vérifications, comme la vérification de compilation de chaque commit et le test de stress.

### Facade Extension

Installez Node 24, la version qu'indique `extension/.nvmrc`.

```sh
cd extension
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # sous Linux : xvfb-run -a npm run test:integration
```

`npm run package` prend les programmes de Facade Framework dans la version que désigne `facadeFrameworkVersion` dans `extension/package.json` ; si votre modification touche `framework/`, définissez `FACADE_FRAMEWORK_PROGRAMS=source` pour les compiler à partir de ce dossier. La suite d'intégration exécute le VS Code officiel que désigne `VSCODE_EXECUTABLE`, avec son propre profil et des CLI factices. Définissez cette variable sous Linux et Windows ; sous macOS, l'installation standard est la valeur par défaut. [Tests de Facade Extension](../../extension/quality/testing.md#commands) donne les détails.

### Facade IDE

Installez Node 24, la version qu'indique `ide/.nvmrc` ; l'installation refuse les autres versions majeures.

```sh
cd ide
npm install
cp node_modules/@vscode/codicons/dist/codicon.ttf src/vs/base/browser/ui/codicons/codicon/
npm run gulp compile-extensions
npm run transpile-client
./scripts/code.sh --user-data-dir=<new folder> --extensions-dir=<new folder>
```

Les étapes `cp` et `compile-extensions` sont nécessaires une fois après l'installation : sans elles, chaque icône est une case vide et les extensions intégrées ne parviennent pas à s'activer. Avant une pull request, exécutez les vérifications et les tests qui couvrent votre modification :

```sh
npm run valid-layers-check
npm run stylelint
npm run gulp -- hygiene
./scripts/test.sh --grep <pattern>
```

Sous Windows, utilisez `scripts\code.bat` avec les mêmes options, et `scripts\test.bat`. [Ingénierie de l'IDE](../../ide/engineering.md#working-on-it) explique chaque étape, et [Publication de l'IDE](../../ide/release.md) décrit comment compiler les programmes d'installation.

### Documentation

Depuis la racine du dépôt, avec Python 3.12, `python3 -B ci/check_docs.py` vérifie que chaque lien relatif de la documentation mène à un fichier et que chaque identifiant de règle cité par le code est défini. Une modification qui ne touche que la documentation passe par cette vérification, et non par les suites de tests du code, sauf si elle modifie une page que le code lit : les pages des API du daemon et du keeper dans `docs/framework/spec/interfaces/`, que vérifient les tests de protocole de Facade Framework, ou `docs/process/ci-acceptance.md`, qui doit être identique à ce qu'affiche `python3 -B ci/acceptance.py table`. Sous Windows, exécutez le `python` de Python 3.12 à la place de `python3`, et générez le tableau avec `python -X utf8 -B ci/acceptance.py table`.

## Apporter une modification

### Avant de commencer

- **Le comportement part de sa spécification.** Ouvrez d'abord une issue pour discuter d'une modification de comportement, ou indiquez la règle qu'elle met en œuvre. Facade Framework et Facade Extension spécifient leur comportement sous forme de règles numérotées, comme `NET-12` ou `PICK-3`, dans [docs/framework/](../../framework/README.md) et [docs/extension/](../../extension/README.md). Les fonctionnalités de Facade IDE sont spécifiées dans [docs/ide/](../../ide/).
- **Les interfaces publiées et les données stockées exigent d'abord l'approbation du propriétaire du dépôt.** Cela couvre les protocoles du daemon et du keeper, la base de données, les identifiants et les fichiers que les produits enregistrent, comme l'indique la [revue de compatibilité](../../framework/islands/engineering.md#compatibility-contracts) (ENG-8).
- **Les fichiers README exigent d'abord l'approbation du propriétaire**, avant que vous créiez, modifiiez, supprimiez, traduisiez, renommiez ou déplaciez un README, comme l'indique la règle [approbation des README](../../../AGENTS.md#readme-approval).
- **C'est le propriétaire qui lance les mises à jour de dépendances.** Une modification qui nécessite une dépendance nouvelle ou différente en explique la raison, et inclut dans le même commit la modification de son fichier de verrouillage (DEV-6).
- **Faites simple.** Les revues appliquent les [principes produit](../../framework/islands/engineering.md#product-principles) du propriétaire : rendez d'abord le chemin normal excellent ; n'ajoutez de la complexité que pour une faille de sécurité ou une perte de données sur le chemin normal ; construisez la version la plus simple et n'optimisez qu'après l'échec d'un test de stress ; n'écrivez ni code ni test pour un problème que personne n'a constaté.

### Spécification, code et tests ensemble

- Modifiez d'abord la règle dont relève le comportement, puis les pages qui la citent, puis le code. Les documents changent dans la même modification que le code (ENG-10).
- Dans les commentaires du code, les noms des tests et les messages de commit, citez les identifiants des règles qu'une modification met en œuvre ou modifie. Un identifiant publié n'est jamais réutilisé.
- Les tests unitaires évoluent avec le code qu'ils couvrent, et la correction d'un bug qui s'est manifesté s'accompagne d'un test qui échoue sans elle (ENG-17, DEV-21). Dans Facade IDE, chaque modification arrive avec des tests ([règles d'ingénierie](../../ide/engineering.md#engineering-rules)). Relancez seul un test qui échoue avant d'en tirer une conclusion (ENG-22).
- Facade Extension traduit dans la même modification chaque texte qu'une personne lit, et les packs linguistiques de Facade IDE ne se compilent pas en présence d'un texte non traduit ; voir [Localisation](#localisation).

### Branches et historique

Créez votre branche à partir de `main` sous le nom `feature/<number>-<name>`, avec le prochain numéro qu'aucune branche locale ou distante n'utilise. `main` n'accepte que des fusions `--no-ff`, après revue, de sorte que chaque pull request arrive sous la forme d'un commit de fusion ([discipline de branches](../../ide/engineering.md#branch-discipline)). Les produits diffèrent par la forme que prennent les commits propres à une branche.

Dans Facade Framework et Facade Extension, une branche est une ligne droite ([historique](../../framework/islands/engineering.md#history)) :

- La branche se compose de `main` suivi d'un commit par îlot qu'elle modifie : aucun commit de fusion, aucun commit de travail en cours, et plus aucun `fixup!` au moment de la fusion (ENG-2). Un îlot (island) est une partie du code dotée de sa propre interface, répertoriée dans l'architecture de chaque produit ([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands)) ; la modification d'un îlot correspond à un commit.
- Dans `framework/`, chaque commit se compile, et Cargo laisse `Cargo.lock` inchangé (ENG-3). La CI compile chaque commit d'une pull request qui modifie `framework/`.
- Pour répondre à une revue, ajoutez un commit `fixup! <title of the commit it fixes>`, puis squashez les fixups avec `git rebase --autosquash <base>` avant la fusion.

Dans Facade IDE, une branche procède par fusions ([discipline de branches](../../ide/engineering.md#branch-discipline)) :

- Fusionnez, ne rebasez jamais, pour que l'historique montre où une fonctionnalité a commencé et où elle s'est terminée.
- Gardez les fichiers de Facade IDE regroupés et, dans les fichiers de VS Code, ajoutez des hooks optionnels plutôt que de réécrire leur logique, pour que la fusion d'une version plus récente de VS Code reste peu coûteuse. Chaque fonctionnalité a un interrupteur, et une fois celui-ci désactivé, on retrouve VS Code d'origine ; l'espace de travail, qui est le produit, fait exception. Le passage à une version plus récente de VS Code est une modification à part entière, soumise à revue, et ne fait jamais partie d'une fonctionnalité.

Une branche ne doit pas modifier `ide/` en même temps que `framework/` ou `extension/`. Scindez une telle modification en une branche pour `ide/` et une branche pour le reste, afin que chacune suive sa propre règle.

### Messages de commit

Les messages de commit sont en anglais. Pour Facade Framework et Facade Extension, le titre est `<crate or module>: <what it does>`, comme `daemon: …`, `panel: …`, `extension tests: …` ou `docs/extension: …`. Le corps indique ce dont la partie modifiée a la charge, comment elle est découpée et quel comportement a changé, et cite les identifiants des règles. Comme le code et ses commentaires, un message dit ce que fait le code : aucun terme de processus, comme island, freeze, spec ou step, et aucun lien vers des fichiers de planification (ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

Cet exemple ne montre que la forme ; ce n'est pas une vraie modification.

## Pull requests

- Ouvrez la pull request vers `main`, et indiquez :
  - ce qui change et pourquoi, ainsi que les identifiants des règles qu'elle met en œuvre ou modifie ;
  - quelles vérifications vous avez exécutées, avec leurs résultats, et lesquelles vous n'avez pas pu exécuter, comme la suite d'intégration sur un système d'exploitation dont vous ne disposez pas.
- La CI s'exécute en fonction des chemins que modifie une pull request : `Framework checks` pour `framework/` ; `Extension checks` pour `extension/`, `framework/` et `docs/extension/` ; `Extension Remote SSH` pour le code de Facade Extension et de Facade Framework ; et `CI acceptance shadow` pour les deux produits, leur documentation et `ci/`. Facade IDE n'a pas de workflow de pull request : exécutez donc ses vérifications vous-même. Corrigez ce qui échoue.
- Rien n'arrive sur `main` sans revue. Le propriétaire fusionne chaque pull request et publie chaque version.

## Localisation

- **Facade Extension** livre chaque texte qu'une personne lit en anglais et dans onze langues, `zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr` et `pl`, dans la même modification que le code qui l'affiche (DEV-18). Faites passer un texte par `vscode.l10n.t` ou par une clé de manifeste `%key%`, exécutez `node scripts/l10n.mjs export`, traduisez les nouveaux textes dans `extension/l10n/`, puis exécutez `node scripts/l10n.mjs check` (DEV-19). Facade Framework, Facade Extension, CLI, YOLO et les noms des CLI ne sont pas traduits (DEV-20).
- **Facade IDE** parle les mêmes onze langues grâce à des packs linguistiques intégrés. Les textes anglais de Facade se trouvent dans `ide/locales/facade.i18n.en.json`, et la traduction de chaque langue dans `ide/locales/<folder>/facade.i18n.json` ; `node build/lib/facade/checkTranslations.ts`, exécuté dans `ide/`, les vérifie, comme l'indique [Localisation de l'IDE](../../ide/localization.md).
- **Documents du dépôt :** [docs/locales/](../README.md) contient les traductions du README, de ce guide et de la politique de sécurité. Elles suivent les fichiers anglais, qui font foi en cas de divergence entre les deux.

## Licence

En contribuant, vous acceptez que vos contributions soient placées sous la [licence MIT](../../../LICENSE.txt) du projet. Il n'y a aucun accord de licence de contributeur à signer ni aucun sign-off à ajouter.
