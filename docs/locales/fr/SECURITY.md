# Politique de sécurité

> Ceci est une traduction de [SECURITY.md](../../../SECURITY.md). En cas de divergence entre les deux, le fichier anglais fait foi.

Cette politique indique ce qui constitue une vulnérabilité de sécurité dans Facade Code, comment en signaler une et ce qui se passe après votre signalement. Les trois produits de Facade Code, Facade Framework, Facade Extension et Facade IDE, sont développés ouvertement sur [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

**Merci de ne pas signaler les vulnérabilités de sécurité dans des issues ou des pull requests publiques.** Signalez-les en privé, comme l'indique [Signaler une vulnérabilité](#signaler-une-vulnérabilité).

## Périmètre

Cette politique couvre les produits de Facade Code tels que ce dépôt les compile et les publie :

- Facade Framework : les programmes `facade` et `facade-mcp`, les services qu'ils exécutent et leurs scripts d'installation ;
- Facade Extension : l'extension d'espace de travail et son Window Component (Composant de fenêtre Facade Code), sur VS Code Marketplace, Open VSX et GitHub Releases ;
- Facade IDE, y compris le code de VS Code qu'il livre ;
- les workflows qui les compilent, les signent et les publient, ainsi que le miroir des versions qui sert `facadecode.com/install.sh`, `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt` et les fichiers situés sous `facadecode.com/releases/`.

Le reste du site facadecode.com est hors périmètre.

Signalez tout ce qui permet à quelqu'un de faire ce que, selon les spécifications des produits, il ne peut pas faire, à commencer par le [modèle de sécurité](../../framework/spec/security.md) de Facade Framework. Par exemple :

- un autre utilisateur du système d'exploitation accède à vos services Facade, à leur socket ou à leur pipe, ou aux fichiers d'exécution de vos agents ;
- un agent, un Guest ou un autre client MCP agit sous l'identité d'un autre agent, ou joint des agents hors de son arbre de création par les outils de Facade alors que YOLO est désactivé ;
- un jeton d'exécution ou une autre information d'identification est conservé ou affiché là où, selon le modèle de sécurité, il ne l'est jamais, comme le stockage, les notes de lancement ou les journaux ;
- `facade machine` ajoute ou supprime une ligne `authorized_keys` qui n'est pas celle de Facade ;
- le panneau de Facade Extension affiche des mots provenant d'une CLI, d'un agent ou d'un dossier sous forme de HTML ou de lien de commande au lieu de texte brut, ou charge autre chose que ses propres fichiers empaquetés ;
- Facade Extension envoie des données hors de votre machine autrement que par Facade Framework ;
- un fichier publié diffère de celui que le workflow de publication a compilé et vérifié.

Les points suivants relèvent d'une conception documentée, et non de vulnérabilités, comme l'expliquent les sections [Ce qui n'est pas fait](../../framework/spec/security.md#not-done) et [Pourquoi cela fonctionne ainsi](../../framework/spec/security.md#why-it-works-this-way) du modèle de sécurité :

- **YOLO, activé par défaut.** Les agents s'exécutent sans les invites d'approbation de leurs CLI, et n'importe quel agent peut trouver tous les agents gérés que Facade Code peut joindre, leur envoyer des messages, les arrêter, les lire et y saisir du texte. C'est ainsi que les agents travaillent ensemble. Désactivez `yolo` dans le `facade.json` de votre Facade home pour conserver les approbations et le bac à sable propres à chaque CLI, et pour limiter chaque agent à son propre arbre de création.
- **YOLO désactivé n'est pas un bac à sable.** Il limite les outils de Facade. Une CLI capable d'exécuter des commandes peut toujours exécuter `facade`, qui agit en votre nom.
- **Code exécuté sous votre utilisateur du système d'exploitation.** L'utilisateur du système d'exploitation est la frontière : tout processus qui s'exécute sous votre identité peut ouvrir les services de Facade et lire ses fichiers d'exécution.
- **Machines connectées.** Les machines que vous connectez se font mutuellement confiance aussi pleinement que le font leurs connexions SSH, et la clé qu'installe `facade machine add` autorise une connexion complète.
- **Logiciels tiers.** Les CLI d'agents comme Claude Code et Codex, VS Code, les autres extensions et les dépendances relèvent de la responsabilité de leurs fournisseurs : signalez au fournisseur un problème qui les concerne. Signalez-le ici lorsque Facade Code le rend exploitable ou livre une version affectée.

Les faiblesses connues mais pas encore tranchées sont répertoriées dans la section [Incohérences et questions ouvertes](../../framework/spec/security.md#inconsistencies-and-open-questions) du modèle de sécurité, comme les jetons d'exécution sur les lignes de commande. Signalez l'une d'elles lorsque vous pouvez montrer davantage que ce qui y est indiqué.

## Versions prises en charge

Les correctifs de sécurité sont livrés dans une nouvelle version de chaque produit concerné. Seule la dernière version stable est prise en charge ; une Pre-release GitHub est une version candidate destinée aux tests.

| Produit | Prise en charge | Lieu de publication |
| --- | --- | --- |
| Facade Framework | la dernière version stable | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), ainsi que via son script d'installation |
| Facade Extension | la dernière version stable | VS Code Marketplace, Open VSX et GitHub Releases |
| Facade IDE (préversion) | la dernière version stable | GitHub Releases |

Chaque paquet de Facade Extension embarque la version de Facade Framework que désigne son manifeste ; les utilisateurs de Facade Extension reçoivent donc un correctif de Facade Framework dans une nouvelle version de Facade Extension.

## Signaler une vulnérabilité

Signalez-la en privé via GitHub : ouvrez le [formulaire de signalement de vulnérabilité](https://github.com/y5ez3g/facadecode/security/advisories/new) du dépôt, ou choisissez **Report a vulnerability** sur sa page [avis de sécurité](https://github.com/y5ez3g/facadecode/security/advisories). Le signalement ne peut être lu que par vous, le propriétaire du dépôt et les personnes à qui le propriétaire demande de l'aide.

Incluez ce que vous pouvez parmi les éléments suivants :

- le produit et la version, à trouver comme l'indique [Bugs et idées](CONTRIBUTING.md#bugs-et-idées), et votre système d'exploitation ;
- ce qu'un attaquant peut faire, et ce dont il a besoin au préalable, comme un accès à votre machine ou à votre compte du système d'exploitation ;
- comment la reproduire, aussi brièvement que possible, avec une preuve de concept si vous en avez une ;
- les paramètres dont elle dépend, par exemple si YOLO est activé, quelles CLI d'agents s'exécutent et quelles machines sont connectées ;
- pour une dépendance vulnérable ou du code de VS Code, quelle version le livre et comment Facade Code l'atteint.

N'incluez ni vrais jetons, ni vraies clés, ni données d'autres personnes.

## Ce qui se passe ensuite

1. **Vous recevez une première réponse** dans le signalement sous 7 jours. Si vous n'avez aucune nouvelle d'ici là, commentez à nouveau le signalement ; si cela reste sans réponse, ouvrez une issue qui indique qu'un signalement attend une réponse, et n'y mettez aucun détail de la vulnérabilité.
2. **Le propriétaire évalue le signalement** avec vous : s'il s'agit d'une vulnérabilité, quelle est sa gravité et quelles versions elle affecte. Si ce n'en est pas une, on vous explique pourquoi.
3. **Le correctif est préparé en privé** et publié dans une nouvelle version de chaque produit concerné. L'objectif est une publication dans les 90 jours suivant votre signalement.
4. **Le correctif et l'avis de sécurité sont publiés ensemble**, une fois qu'une version contient le correctif. Voir [Divulgation et avis de sécurité](#divulgation-et-avis-de-sécurité).

## Divulgation et avis de sécurité

Facade Code pratique la divulgation coordonnée : merci de garder la vulnérabilité confidentielle jusqu'à la publication de son avis de sécurité. Si aucune version ne la corrige dans les 90 jours suivant votre signalement, le propriétaire convient avec vous d'une date de publication.

L'avis de sécurité indique les versions affectées et les versions corrigées et, le cas échéant, un identifiant CVE, que le propriétaire demande à GitHub, autorité de numérotation CVE. Les avis publiés se trouvent sur la page [avis de sécurité](https://github.com/y5ez3g/facadecode/security/advisories) du dépôt, et les notes de version présentent les correctifs de sécurité en premier.

## Protection juridique

Si vous menez des recherches sur une vulnérabilité et la signalez de bonne foi dans le cadre de cette politique, le propriétaire n'engagera aucune action en justice contre vous à ce titre. Agir de bonne foi signifie que vous :

- ne testez que sur des machines, des comptes et des agents qui vous appartiennent, ou que vous avez l'autorisation d'utiliser ;
- menez vos expériences dans un Facade home temporaire, jamais contre les agents, les machines ou les données d'autres personnes ;
- vous arrêtez une fois la vulnérabilité démontrée, et ne conservez rien de ce que vous avez trouvé qui ne vous appartient pas ;
- gardez la vulnérabilité confidentielle jusqu'à ce que son avis de sécurité soit publié ou que la date convenue arrive.

## Crédits

L'avis de sécurité vous mentionne comme auteur du signalement, sauf si vous demandez à ne pas être nommé.
