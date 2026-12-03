<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**L'orchestrateur multi-agents pour VS Code.**

Exécutez la CLI de chaque agent, modifiez le code et relisez les changements dans la même fenêtre de l'IDE. Utilisez vos propres comptes et abonnements, et laissez les agents collaborer entre fenêtres et machines.

[![Site web: facadecode.com](https://img.shields.io/badge/Site%20web-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: installer](https://img.shields.io/badge/VS%20Code%20Marketplace-installer-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: installer](https://img.shields.io/badge/Open%20VSX-installer-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: télécharger l'IDE](https://img.shields.io/badge/Releases-t%C3%A9l%C3%A9charger%20l%27IDE-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: signaler un bug](https://img.shields.io/badge/Issues-signaler%20un%20bug-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · **Français** · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![Regardez la démonstration de 2 minutes sur facadecode.com](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## Installation

```sh
code --install-extension facade.facadecode
```

Vous pouvez aussi installer **Facade Code** depuis le [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) ou [Open VSX](https://open-vsx.org/extension/facade/facadecode). Utilisez la version de bureau de VS Code. Des paquets x64 et arm64 sont disponibles pour macOS, Linux et Windows.

L'extension inclut Facade Framework. Installez la CLI de votre choix sur la machine qui exécutera l'agent et connectez-vous sur cette machine si la CLI l'exige. Consultez les [types de CLI pris en charge](../../../extension/README.md#supported-agent-clis).

> **Par défaut, les agents s'exécutent sans invite d'approbation lorsque la CLI le permet.** Désactivez `yolo` sur la machine d'exécution pour utiliser les demandes d'approbation et le bac à sable de la CLI. Chaque lancement ou reprise lit le réglage en vigueur. Consultez la [procédure d'installation de l'extension](../../../extension/README.md#install).

## Agent Panel

**Vos agents et votre code dans la même fenêtre.**

Facade Code exécute la CLI propre à chaque agent dans un onglet de terminal à côté de vos fichiers, avec les outils et le compte de la CLI. Le panneau affiche les agents en cours d'exécution que Facade Code gère et qui correspondent au filtre actif.

- **Ouvrir le terminal depuis la carte.** Quand vous fermez un onglet de terminal, l'agent continue de s'exécuter. Fermer un onglet épinglé retire aussi le Pin de l'agent dans cet espace de travail. Sélectionnez sa carte pour rouvrir le terminal.
- **Suivre l'état d'un agent.** Les cartes indiquent une activité, une demande d'intervention, une erreur ou la dernière saisie. Les détails donnent le nom de la session ou le titre du terminal, la référence de l'agent, l'heure de démarrage et son emplacement. Les agents continuent de s'exécuter quand vous rechargez la fenêtre.
- **Choisir un dossier ou un worktree.** Lancez l'agent dans le dossier de votre choix ou créez un worktree Git pour isoler les modifications. Utilisez **Pin** pour rouvrir son terminal ou tenter de restaurer sa session à la prochaine ouverture de l'espace de travail. Un Pin sans session enregistrée peut lancer un nouvel agent avec l'entrée de CLI actuelle. Pour reprendre une session enregistrée, choisissez **Resume Agent...**. Consultez le [fonctionnement de Pin et Resume](../../../extension/GUIDE.md#resume-and-pin).

## Agent Use

**Déléguez des tâches et faites collaborer les agents.**

Une fois connecté aux outils MCP de Facade par une CLI compatible, un agent peut lancer d'autres agents. Dans la limite de ses accès, il peut aussi les trouver, les arrêter, leur envoyer des messages, lire leur terminal, saisir du texte et appuyer sur des touches.

- **Lancer un agent.** Demandez à un agent de choisir une CLI configurée, une machine accessible et un dossier ou un nouveau worktree pour un autre agent, puis de lui confier sa première tâche.
- **Envoyer des messages.** Facade Code colle le message en un seul bloc. Si une saisie non envoyée ou une demande de réponse bloque le champ de saisie, Facade Code attend qu'il soit libre et signale un échec si le message ne peut pas partir. Vous pouvez utiliser `facade send` dans un terminal pour envoyer un message et, si besoin, attendre la réponse associée.
- **Aider un agent en attente.** Consultez son terminal ou saisissez une réponse. Quand un agent enfant attend une saisie reconnue ou reste en erreur pendant 30 secondes, Facade Code avertit l'agent qui l'a lancé.

## Agent Mesh

**Faites collaborer les agents entre fenêtres et machines.**

Les fenêtres qui partagent le même répertoire Facade consultent les mêmes données d'agents dans Framework. Pour travailler avec les agents d'une autre machine, connectez-la depuis **Gérer les machines...**.

- **Travailler entre fenêtres.** Par défaut, le filtre **Automatique** affiche les agents associés à l'espace de travail courant. **Tous** affiche les agents gérés en cours d'exécution sur les machines accessibles. Avec `yolo` activé, un agent peut agir sur les agents auxquels son Framework a accès. Quand `yolo` est désactivé, l'accès se limite à son arbre de création.
- **Travailler à distance.** Dans une fenêtre [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh), l'extension d'espace de travail s'exécute sur l'hôte SSH et utilise ses fichiers, ses outils et ses comptes. Pour accéder à une autre machine, établissez une connexion Facade depuis l'hôte de l'espace de travail. La machine distante peut exécuter Facade Framework et la CLI choisie sans VS Code. Consultez la [connexion à une machine](../../../extension/GUIDE.md#machines-and-remote-windows).
- **Coordonner depuis votre téléphone.** Connectez l'application mobile Claude à une session Claude Code sur votre ordinateur à l'aide de [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control). Cette session peut coordonner d'autres agents via Facade Code et transmettre l'avancement directement sur votre téléphone.

<sub>Remote Control nécessite une version prise en charge de Claude Code, un abonnement éligible et une connexion disposant de toutes les autorisations requises. Consultez ses [conditions de configuration](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Facade Code IDE (Preview)

**Plusieurs projets. Une seule fenêtre.**

Organisez vos projets, vos worktrees de fonctionnalités et vos équipes d'agents dans une barre d'espace de travail dédiée. Basculez entre vos projets avec leurs fichiers et terminaux associés, pendant que les agents continuent de travailler en arrière-plan.

Téléchargez la préversion de l'IDE : [macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [Toutes les versions](https://github.com/y5ez3g/facadecode/releases)

L'IDE est un fork de VS Code qui s'installe aux côtés de votre éditeur existant sans rien partager avec lui : les paramètres, les extensions et la commande `facade` sont totalement indépendants. Ses extensions proviennent d'[Open VSX](https://open-vsx.org) ; quelques extensions propriétaires de Microsoft, telles que Remote Development et C/C++, fonctionnent uniquement sur les versions officielles de Microsoft. L'architecture et les spécifications sont détaillées dans [`docs/ide/`](../../ide/).

## Compilation depuis les sources

- **Extension :** Fournissez [`extension/AGENTS.md`](../../../extension/AGENTS.md) à votre agent de code pour compiler le package.
- **IDE :** Fournissez [`docs/ide/RELEASE.md`](../../ide/release.md) à votre agent de code pour compiler l'application.

Pour consulter les directives de contribution et la discipline relative aux branches, reportez-vous à [`CONTRIBUTING.md`](CONTRIBUTING.md) et [`docs/ide/ENGINEERING.md`](../../ide/engineering.md).

## Retours

- **Bugs et idées** : [GitHub Issues](https://github.com/y5ez3g/facadecode/issues), ou **Aide > Signaler un problème** dans l'IDE.
- **Vulnérabilités de sécurité** : Veuillez les signaler de manière privée conformément à [`SECURITY.md`](SECURITY.md).

## Licence

Licence MIT. Consultez [`LICENSE.txt`](../../../LICENSE.txt). L'IDE est un fork de VS Code et conserve la mention MIT de VS Code dans [`ide/LICENSE.txt`](../../../ide/LICENSE.txt).

<sub>Facade Code est un produit indépendant qui n'est ni affilié, ni approuvé, ni sponsorisé par les fournisseurs des outils tiers présentés. Toutes les marques et tous les logos de tiers appartiennent à leurs propriétaires respectifs.</sub>
