<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**O orquestrador multiagente para o VS Code.**

Execute a CLI de cada agente, edite o código e revise as alterações na mesma janela da IDE. Use suas próprias contas e planos de assinatura, e deixe os agentes colaborarem entre janelas e máquinas.

[![Site: facadecode.com](https://img.shields.io/badge/Site-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: instalar](https://img.shields.io/badge/VS%20Code%20Marketplace-instalar-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: instalar](https://img.shields.io/badge/Open%20VSX-instalar-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: baixar o IDE](https://img.shields.io/badge/Releases-baixar%20o%20IDE-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: reportar um bug](https://img.shields.io/badge/Issues-reportar%20um%20bug-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · **Português (Brasil)** · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![Assista à demonstração de 2 minutos em facadecode.com](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## Instalação

```sh
code --install-extension facade.facadecode
```

Você também pode instalar o **Facade Code** pelo [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) ou pelo [Open VSX](https://open-vsx.org/extension/facade/facadecode). Use a versão para desktop do VS Code. Há pacotes x64 e arm64 para macOS, Linux e Windows.

A extensão inclui o Facade Framework. Instale a CLI na máquina em que o agente será executado e faça login nessa máquina, se a CLI exigir. Consulte os [tipos de CLI compatíveis](../../../extension/README.md#supported-agent-clis).

> **Por padrão, os agentes são executados sem solicitações de aprovação quando a CLI permite.** Desative `yolo` na máquina em que o agente é executado para usar os pedidos de aprovação e o ambiente isolado da própria CLI. A configuração em vigor é lida sempre que um agente é iniciado ou retomado. Consulte a [instalação da extensão](../../../extension/README.md#install).

## Agent Panel

**Seu código e seus agentes na mesma janela.**

O Facade Code executa a CLI de cada agente em uma guia de terminal ao lado dos seus arquivos. O agente usa as ferramentas e a conta da própria CLI. O painel mostra os agentes em execução gerenciados pelo Facade Code que correspondem ao filtro atual.

- **Abra o terminal pelo cartão.** Ao fechar a guia do terminal, o agente continua em execução. Fechar uma guia fixada também remove o Pin do agente no espaço de trabalho. Selecione o cartão para reabrir o terminal.
- **Acompanhe o estado dos agentes.** Os cartões mostram atividade, pedidos de intervenção, erros ou a última entrada. Os detalhes mostram o nome da sessão ou o título do terminal, a referência do agente, a hora de início e a localização. Os agentes continuam em execução quando você recarrega a janela.
- **Escolha uma pasta ou um worktree.** Execute o agente na pasta escolhida ou crie um worktree do Git para isolar as alterações. Use **Pin** para reabrir o terminal do agente ou tentar restaurar a sessão da próxima vez que abrir o espaço de trabalho. Um Pin sem sessão salva pode iniciar um novo agente com a entrada de CLI atual. Para continuar uma sessão salva, selecione **Resume Agent...**. Veja [como funcionam Pin e Resume](../../../extension/GUIDE.md#resume-and-pin).

## Agent Use

**Delegue tarefas e permita a colaboração entre agentes.**

Quando uma CLI compatível se conecta às ferramentas MCP do Facade, seu agente pode iniciar outros agentes. Dentro do seu alcance, também pode localizar e parar agentes, trocar mensagens, ler o conteúdo dos terminais, digitar texto e pressionar teclas.

- **Inicie agentes.** Peça a um agente que escolha uma CLI configurada, uma máquina acessível e uma pasta ou um novo worktree para outro agente. Ele também pode atribuir a primeira tarefa ao novo agente.
- **Envie mensagens.** O Facade Code cola a mensagem toda de uma vez. Se houver texto ainda não enviado ou um prompt aguardando resposta, ele espera o campo de entrada ficar livre. Se não conseguir enviar a mensagem, informa a falha. Você pode usar `facade send` no terminal para enviar uma mensagem e, se quiser, aguardar a resposta correspondente.
- **Ajude um agente que está aguardando.** Leia o terminal ou digite uma resposta. Quando um agente subordinado fica 30 segundos esperando um tipo de entrada reconhecido ou em estado de erro, o Facade Code avisa o agente que o iniciou.

## Agent Mesh

**Faça agentes em janelas e máquinas diferentes trabalharem juntos.**

As janelas que compartilham o mesmo diretório do Facade consultam os mesmos registros de agentes no Framework. Para trabalhar com agentes em outra máquina, conecte-a em **Gerenciar máquinas...**.

- **Trabalhe em várias janelas.** O filtro padrão **Automático** mostra os agentes associados ao espaço de trabalho atual. **Todos** mostra os agentes gerenciados em execução nas máquinas acessíveis. Com `yolo` ativado, um agente pode atuar sobre os agentes que seu Framework consegue alcançar. Com `yolo` desativado, ele só tem acesso à própria árvore de criação de agentes.
- **Use um espaço de trabalho remoto.** Em uma janela do [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh), a extensão de espaço de trabalho é executada no host SSH e usa os arquivos, as ferramentas e as contas desse host. Para acessar outra máquina, estabeleça a conexão do Facade a partir do host do espaço de trabalho. A máquina de destino pode executar o Facade Framework e a CLI escolhida sem o VS Code. Saiba [como conectar uma máquina](../../../extension/GUIDE.md#machines-and-remote-windows).
- **Coordene pelo celular.** Conecte o aplicativo móvel do Claude a uma sessão do Claude Code em seu computador usando o [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control). Essa sessão pode coordenar outros agentes pelo Facade Code e relatar o progresso de volta ao seu telefone.

<sub>O Remote Control requer uma versão compatível do Claude Code, um plano de assinatura elegível e login de escopo completo. Consulte seus [requisitos de configuração](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Facade Code IDE (Preview)

**Múltiplos projetos. Uma única janela.**

Organize projetos, worktrees de funcionalidades e equipes de agentes em uma barra de espaço de trabalho dedicada. Alterne entre projetos com seus respectivos arquivos e terminais, enquanto os agentes continuam trabalhando em segundo plano.

Baixe a versão prévia da IDE: [macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [Todas as versões](https://github.com/y5ez3g/facadecode/releases)

A IDE é um fork do VS Code que é instalado ao lado do seu editor existente e não compartilha nada com ele: configurações, extensões e o comando `facade` são totalmente separados. Suas extensões vêm do [Open VSX](https://open-vsx.org); algumas extensões proprietárias da Microsoft, como o Remote Development e o C/C++, funcionam apenas em compilações oficiais da Microsoft. A arquitetura e as especificações estão em [`docs/ide/`](../../ide/).

## Compilando a partir do código-fonte

- **Extensão:** Forneça [`extension/AGENTS.md`](../../../extension/AGENTS.md) ao seu agente de codificação para compilar o pacote.
- **IDE:** Forneça [`docs/ide/RELEASE.md`](../../ide/release.md) ao seu agente de codificação para compilar o aplicativo.

Para diretrizes de contribuição e disciplina de branches, consulte [`CONTRIBUTING.md`](CONTRIBUTING.md) e [`docs/ide/ENGINEERING.md`](../../ide/engineering.md).

## Feedback

- **Bugs e ideias**: [GitHub Issues](https://github.com/y5ez3g/facadecode/issues), ou **Ajuda > Reportar Problema** na IDE.
- **Vulnerabilidades de segurança**: Relate de forma privada de acordo com o [`SECURITY.md`](SECURITY.md).

## Licença

Licença MIT. Consulte [`LICENSE.txt`](../../../LICENSE.txt). A IDE é um fork do VS Code e mantém o aviso da licença MIT do VS Code em [`ide/LICENSE.txt`](../../../ide/LICENSE.txt).

<sub>O Facade Code é um produto independente e não é afiliado, endossado ou patrocinado pelos provedores das ferramentas de terceiros exibidas. Todas as marcas registradas e logotipos de terceiros pertencem aos seus respectivos proprietários.</sub>
