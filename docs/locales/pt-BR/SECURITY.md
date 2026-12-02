# Política de segurança

> Esta é uma tradução de [SECURITY.md](../../../SECURITY.md). Onde os dois diferirem, prevalece o arquivo em inglês.

Esta política explica o que conta como vulnerabilidade de segurança no Facade Code, como relatar uma e o que acontece depois que você a relata. Os três produtos do Facade Code, o Facade Framework, o Facade Extension e o Facade IDE, são desenvolvidos abertamente em [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

**Por favor, não relate vulnerabilidades de segurança por meio de issues ou pull requests públicos.** Relate-as de forma privada, como explica [Relatar uma vulnerabilidade](#relatar-uma-vulnerabilidade).

## Escopo

Esta política abrange os produtos do Facade Code tal como este repositório os compila e publica:

- Facade Framework: os programas `facade` e `facade-mcp`, os serviços que eles executam e os scripts de instalação deles;
- Facade Extension: a extensão de workspace e o Window Component dela (Componente de Janela do Facade Code), no VS Code Marketplace, no Open VSX e no GitHub Releases;
- Facade IDE, incluindo o código do VS Code que ele distribui;
- os workflows que os compilam, assinam e publicam, e o espelho de versões que serve `facadecode.com/install.sh`, `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt` e os arquivos em `facadecode.com/releases/`.

O restante do site facadecode.com está fora do escopo.

Relate qualquer coisa que permita a alguém fazer o que as especificações dos produtos dizem que não se pode fazer, a começar pelo [modelo de segurança](../../framework/spec/security.md) do Facade Framework. Por exemplo:

- outro usuário do sistema operacional alcança os seus serviços do Facade, o socket ou o pipe deles, ou os arquivos de execução dos seus agentes;
- um agente, um Guest ou outro cliente MCP age como um agente diferente, ou alcança agentes fora da própria árvore de criação pelas ferramentas do Facade enquanto o YOLO está desativado;
- um token de execução ou outra credencial é guardado ou mostrado onde o modelo de segurança diz que ele nunca fica, como o armazenamento, as notas de inicialização ou os logs;
- `facade machine` adiciona ou remove uma linha de `authorized_keys` que não é do próprio Facade;
- o painel do Facade Extension mostra palavras de uma CLI, de um agente ou de uma pasta como HTML ou como link de comando em vez de texto simples, ou carrega qualquer coisa além dos próprios arquivos empacotados;
- o Facade Extension envia dados para fora da sua máquina sem passar pelo Facade Framework;
- um arquivo publicado difere daquele que o workflow de publicação compilou e verificou.

Os itens a seguir fazem parte do design documentado e não são vulnerabilidades, como explicam as seções [O que não é feito](../../framework/spec/security.md#not-done) e [Por que funciona assim](../../framework/spec/security.md#why-it-works-this-way) do modelo de segurança:

- **YOLO, ativado por padrão.** Os agentes rodam sem as solicitações de aprovação das CLIs deles, e qualquer agente pode encontrar todo agente gerenciado que o Facade Code alcança, enviar mensagens a ele, pará-lo, lê-lo e digitar nele. É assim que os agentes trabalham juntos. Desative o `yolo` no `facade.json` do seu Facade home para manter as aprovações e o sandbox próprios de cada CLI e para limitar cada agente à própria árvore de criação.
- **YOLO desativado não é um sandbox.** Ele limita as ferramentas do Facade. Uma CLI que pode executar comandos ainda pode executar `facade`, que age como você.
- **Código executado como o seu usuário do sistema operacional.** O usuário do sistema operacional é o limite: qualquer processo executado como você pode abrir os serviços do Facade e ler os arquivos de execução dele.
- **Máquinas conectadas.** As máquinas que você conecta confiam umas nas outras tão plenamente quanto os logins SSH entre elas, e a chave que `facade machine add` instala permite um login completo.
- **Software de terceiros.** CLIs de agentes como o Claude Code e o Codex, o VS Code, outras extensões e as dependências são responsabilidade dos respectivos fornecedores: relate um problema neles ao fornecedor. Relate-o aqui quando o Facade Code o torna explorável ou distribui uma versão afetada.

Fraquezas conhecidas, mas ainda não decididas, estão listadas em [Inconsistências e questões em aberto](../../framework/spec/security.md#inconsistencies-and-open-questions), no modelo de segurança, como tokens de execução em linhas de comando. Relate uma delas quando puder mostrar mais do que está listado lá.

## Versões com suporte

As correções de segurança saem em uma nova versão de cada produto afetado. Apenas a versão estável mais recente tem suporte; um Pre-release do GitHub é um candidato para testes.

| Produto | Com suporte | Onde é publicado |
| --- | --- | --- |
| Facade Framework | a versão estável mais recente | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), também pelo script de instalação dele |
| Facade Extension | a versão estável mais recente | VS Code Marketplace, Open VSX e GitHub Releases |
| Facade IDE (versão prévia) | a versão estável mais recente | GitHub Releases |

Cada pacote do Facade Extension traz a versão do Facade Framework que o manifesto dele indica, então os usuários do Facade Extension recebem uma correção do Facade Framework em uma nova versão do Facade Extension.

## Relatar uma vulnerabilidade

Relate-a de forma privada pelo GitHub: abra o [formulário de relatório de vulnerabilidade](https://github.com/y5ez3g/facadecode/security/advisories/new) do repositório ou escolha **Report a vulnerability** na página de [avisos de segurança](https://github.com/y5ez3g/facadecode/security/advisories) dele. Só você, o proprietário do repositório e as pessoas que o proprietário chamar para ajudar podem ler o relatório.

Inclua o que puder dos itens a seguir:

- o produto e a versão, encontrados como mostra [Bugs e ideias](CONTRIBUTING.md#bugs-e-ideias), e o seu sistema operacional;
- o que um atacante consegue fazer e do que ele precisa antes, como acesso à sua máquina ou à sua conta do sistema operacional;
- como reproduzi-la, da forma mais breve possível, com uma prova de conceito, se você tiver uma;
- as configurações de que ela depende, como se o YOLO está ativado, quais CLIs de agentes rodam e quais máquinas estão conectadas;
- no caso de uma dependência vulnerável ou de código do VS Code, qual versão o distribui e como o Facade Code chega até ele.

Deixe de fora tokens reais, chaves e dados de outras pessoas.

## O que acontece em seguida

1. **Você recebe uma primeira resposta** no relatório em até 7 dias. Se não tiver notícias até lá, comente de novo no relatório; se isso continuar sem resposta, abra uma issue dizendo que há um relatório aguardando resposta e deixe de fora dela todos os detalhes da vulnerabilidade.
2. **O proprietário avalia o relatório** com você: se é uma vulnerabilidade, qual a gravidade e quais versões ela afeta. Se não for uma vulnerabilidade, você é informado do motivo.
3. **A correção é preparada em privado** e lançada em uma nova versão de cada produto afetado. O objetivo é lançar uma versão em até 90 dias a partir do seu relatório.
4. **A correção e o aviso de segurança são publicados juntos**, assim que uma versão trouxer a correção. Veja [Divulgação e avisos de segurança](#divulgação-e-avisos-de-segurança).

## Divulgação e avisos de segurança

O Facade Code segue a divulgação coordenada: por favor, mantenha a vulnerabilidade em sigilo até que o aviso de segurança dela seja publicado. Se nenhuma versão a corrigir em até 90 dias a partir do seu relatório, o proprietário combina com você uma data de publicação.

O aviso de segurança indica as versões afetadas e as corrigidas e, quando aplicável, um ID de CVE, que o proprietário solicita ao GitHub, uma CVE Numbering Authority. Os avisos publicados ficam na página de [avisos de segurança](https://github.com/y5ez3g/facadecode/security/advisories) do repositório, e as notas de versão listam primeiro as correções de segurança.

## Porto seguro (safe harbor)

Se você pesquisar e relatar uma vulnerabilidade de boa-fé, de acordo com esta política, o proprietário não tomará medidas legais contra você por isso. Boa-fé significa que você:

- testa apenas em máquinas, contas e agentes que são seus ou que você tem permissão para usar;
- executa os seus experimentos em um Facade home temporário, nunca contra agentes, máquinas ou dados de outras pessoas;
- interrompe a pesquisa assim que tiver demonstrado a vulnerabilidade e não guarda nada que tenha encontrado e que não seja seu;
- mantém a vulnerabilidade em sigilo até que o aviso de segurança dela seja publicado ou chegue a data que você combinou.

## Crédito

O aviso de segurança dá a você o crédito como autor do relatório, a menos que você peça para não ser nomeado.
