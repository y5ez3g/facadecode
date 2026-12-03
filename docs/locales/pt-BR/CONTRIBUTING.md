# Como contribuir com o Facade Code

> Esta é uma tradução de [CONTRIBUTING.md](../../../CONTRIBUTING.md). Onde os dois diferirem, prevalece o arquivo em inglês.

Obrigado por ajudar. O Facade Code é um orquestrador multiagente para o VS Code: ele executa CLIs de agentes, como o Claude Code e o Codex, ao lado do seu código e permite que elas trabalhem juntas, entre janelas e máquinas. Ele é desenvolvido abertamente em [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) como três produtos:

| Produto | O que é | Código |
| --- | --- | --- |
| Facade Framework | Executa as CLIs de agentes nas suas máquinas, com `facade` para pessoas e scripts e `facade-mcp` para agentes e aplicativos | `framework/`, em Rust |
| Facade Extension | Traz esses agentes para o VS Code: um painel de agentes e os terminais deles | `extension/`, em TypeScript |
| Facade IDE | Um fork do VS Code com uma barra de workspaces para projetos, worktrees e equipes de agentes, em versão prévia | `ide/`, em TypeScript |

Este guia explica como relatar um bug ou sugerir uma ideia, como compilar e testar cada produto e como uma alteração chega ao `main`. Relate vulnerabilidades de segurança de forma privada, como explica o [SECURITY.md](SECURITY.md). Os agentes de codificação também seguem o [AGENTS.md](../../../AGENTS.md).

## Bugs e ideias

As issues são para bugs e ideias. Para entender como o Facade Code funciona, leia o [README](README.md) e a [documentação](../../README.md); um erro neles é um bug como outro qualquer.

Pesquise primeiro nas [issues existentes](https://github.com/y5ez3g/facadecode/issues) e depois abra uma com o modelo Bug report ou Feature request. No Facade IDE, Help > Report Issue (Ajuda > Relatar Problema) abre uma com a sua versão já preenchida.

Para um bug, informe:

- o que você fez, o que esperava e o que aconteceu em vez disso;
- qual produto e qual versão, como mostra a tabela abaixo, e o seu sistema operacional;
- para um problema com um agente, qual CLI de agente e qual versão;
- quaisquer linhas de log que mostrem o problema, com tokens, chaves e outras informações privadas removidos. O Facade Framework guarda os logs dele em `framework/logs/` dentro do seu Facade home, que é `~/.facade`, a menos que `FACADE_HOME` indique outra pasta.

| Produto | Onde encontrar a versão |
| --- | --- |
| Facade Framework | `facade --version`, que imprime `facade <build>`. O Facade IDE instala um comando com o mesmo nome; quando ele vem primeiro no seu PATH, você obtém, em vez disso, a versão de lançamento da IDE, com a versão do VS Code dela ao lado. |
| Facade Extension | A versão do Facade Code no Extensions view (modo de exibição Extensões) do VS Code |
| Facade IDE | Help > About (Ajuda > Sobre) |

Para uma ideia, diga o que você quer realizar, e não apenas a alteração que tem em mente.

Um problema na própria CLI de agente, como o Claude Code ou o Codex, cabe ao fornecedor dessa CLI. Relate-o aqui quando o Facade Code erra ao iniciar uma CLI, ao lê-la ou ao digitar nela.

## Compilar e testar

Cada produto é compilado de forma independente, a partir da própria pasta. Os testes do Facade Framework e do Facade Extension são isolados: usam Facade homes e perfis de editor temporários, com CLIs de agentes falsas, por isso nunca tocam nos seus próprios agentes, no seu editor nem nas suas contas de CLI. Faça o mesmo quando experimentar uma build manualmente: use um Facade home temporário, como mostra o [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home), e pastas de editor novas.

### Facade Framework

Instale o Rust com o [rustup](https://rustup.rs). Em `framework/`, `rustup toolchain install` instala a versão que o `rust-toolchain.toml` fixa. No Windows, o Rust compila com a toolchain MSVC.

```sh
cd framework
cargo build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # no Windows, no PowerShell: scripts\test-all.ps1
```

O `scripts/test-all.sh` executa todos os testes em uma pasta temporária própria e falha quando um teste falha, escreve na pasta home ou deixa um processo para trás. [Testes do Framework](../../framework/quality/testing.md#commands) traz as outras verificações, como a verificação de build de cada commit e o teste de estresse.

### Facade Extension

Instale o Node 24, a versão que o `extension/.nvmrc` indica.

```sh
cd extension
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # no Linux: xvfb-run -a npm run test:integration
```

O `npm run package` obtém os programas do Facade Framework da versão publicada que `facadeFrameworkVersion` em `extension/package.json` indica; quando a sua alteração envolve `framework/`, defina `FACADE_FRAMEWORK_PROGRAMS=source` para compilá-los a partir dele. A suíte de integração executa o VS Code oficial que `VSCODE_EXECUTABLE` indica, com um perfil próprio e CLIs falsas. Defina essa variável no Linux e no Windows; no macOS, o padrão é a instalação convencional. [Testes da extensão](../../extension/quality/testing.md#commands) traz os detalhes.

### Facade IDE

Instale o Node 24, a versão que o `ide/.nvmrc` indica; a instalação recusa outras versões principais.

```sh
cd ide
npm install
cp node_modules/@vscode/codicons/dist/codicon.ttf src/vs/base/browser/ui/codicons/codicon/
npm run gulp compile-extensions
npm run transpile-client
./scripts/code.sh --user-data-dir=<new folder> --extensions-dir=<new folder>
```

As etapas `cp` e `compile-extensions` são necessárias uma vez após a instalação: sem elas, todos os ícones aparecem como caixas vazias e as extensões internas falham na ativação. Antes de abrir um pull request, execute as verificações e os testes que cobrem a sua alteração:

```sh
npm run valid-layers-check
npm run stylelint
npm run gulp -- hygiene
./scripts/test.sh --grep <pattern>
```

No Windows, use `scripts\code.bat` com as mesmas flags, e `scripts\test.bat`. [Engenharia da IDE](../../ide/engineering.md#working-on-it) explica cada etapa, e [Lançamento da IDE](../../ide/release.md) explica como gerar os instaladores.

### Documentação

A partir da raiz do repositório, com o Python 3.12, `python3 -B ci/check_docs.py` verifica se todo link relativo na documentação leva a um arquivo e se todo ID de regra que o código cita está definido. Uma alteração apenas na documentação passa por essa verificação, e não pelas suítes de código, a menos que altere uma página que o código lê: as páginas das APIs do daemon e do keeper em `docs/framework/spec/interfaces/`, que os testes de protocolo do Facade Framework verificam, ou `docs/process/ci-acceptance.md`, que deve ser igual ao que `python3 -B ci/acceptance.py table` imprime. No Windows, execute o `python` do Python 3.12 no lugar de `python3`, e gere a tabela com `python -X utf8 -B ci/acceptance.py table`.

## Fazer uma alteração

### Antes de começar

- **O comportamento começa pela especificação.** Abra primeiro uma issue para discutir uma alteração de comportamento, ou aponte a regra que ela implementa. O Facade Framework e o Facade Extension especificam o comportamento deles como regras numeradas, como `NET-12` ou `PICK-3`, em [docs/framework/](../../framework/README.md) e [docs/extension/](../../extension/README.md). As funcionalidades do Facade IDE são especificadas em [docs/ide/](../../ide/).
- **Interfaces publicadas e dados armazenados precisam primeiro da aprovação do proprietário do repositório.** Isso abrange os protocolos do daemon e do keeper, o banco de dados, os IDs e os arquivos que os produtos salvam, como diz a [revisão de compatibilidade](../../framework/islands/engineering.md#compatibility-contracts) (ENG-8).
- **Arquivos README precisam primeiro da aprovação do proprietário**, antes que você crie, edite, exclua, traduza, renomeie ou mova algum deles, como diz a regra de [aprovação de README](../../../AGENTS.md#readme-approval).
- **O proprietário é quem inicia as atualizações de dependências.** Uma alteração que precisa de uma dependência nova ou diferente explica por quê e traz a alteração do lockfile no mesmo commit (DEV-6).
- **Mantenha a simplicidade.** As revisões aplicam os [princípios de produto](../../framework/islands/engineering.md#product-principles) do proprietário: primeiro torne excelente o caminho normal; acrescente complexidade apenas para uma brecha de segurança ou para dados perdidos no caminho normal; construa a versão mais simples e otimize só depois que um teste de estresse falhar; não escreva código nem teste para um problema que ninguém viu.

### Especificação, código e testes juntos

- Altere primeiro a regra responsável pelo comportamento, depois as páginas que a citam e depois o código. Os documentos mudam na mesma alteração que o código (ENG-10).
- Cite os IDs das regras que uma alteração implementa ou altera nos comentários do código, nos nomes dos testes e nas mensagens de commit. Um ID já publicado nunca é reutilizado.
- Os testes unitários mudam junto com o código que cobrem, e a correção de um bug que apareceu vem com um teste que falha sem ela (ENG-17, DEV-21). No Facade IDE, toda alteração entra com testes ([regras de engenharia](../../ide/engineering.md#engineering-rules)). Antes de tirar uma conclusão, execute de novo, isoladamente, um teste que falhou (ENG-22).
- O Facade Extension traduz todo texto que uma pessoa lê na mesma alteração, e os pacotes de idiomas do Facade IDE não compilam com um texto sem tradução; veja [Localização](#localização).

### Branches e histórico

Crie o branch a partir do `main` como `feature/<number>-<name>`, com o próximo número que nenhum branch local ou remoto usa. O `main` só recebe merges `--no-ff`, depois da revisão, de modo que todo pull request entra como um commit de merge ([disciplina de branches](../../ide/engineering.md#branch-discipline)). Os produtos diferem quanto à forma dos commits próprios de um branch.

No Facade Framework e no Facade Extension, um branch é uma linha reta ([histórico](../../framework/islands/engineering.md#history)):

- O branch é o `main` seguido de um commit por ilha que ele altera: sem commits de merge, sem commits de trabalho em andamento e sem nenhum `fixup!` restante na hora do merge (ENG-2). Uma ilha (island) é uma parte do código com interface própria, listada na arquitetura de cada produto ([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands)); uma alteração em uma ilha é um commit.
- Em `framework/`, todo commit compila, e o Cargo deixa o `Cargo.lock` como está (ENG-3). A CI compila cada commit de um pull request que altera `framework/`.
- Para responder a uma revisão, adicione um commit `fixup! <title of the commit it fixes>` e faça squash dos fixups com `git rebase --autosquash <base>` antes do merge.

No Facade IDE, um branch faz merge ([disciplina de branches](../../ide/engineering.md#branch-discipline)):

- Faça merge, nunca rebase, para que o histórico mostre onde uma funcionalidade começou e terminou.
- Mantenha os arquivos do Facade IDE juntos e, nos arquivos do VS Code, adicione hooks opcionais em vez de reescrever a lógica deles, para que fazer merge de um VS Code mais novo continue dando pouco trabalho. Toda funcionalidade tem uma chave para ligar e desligar, e desligada significa o VS Code padrão; o workspace, que é o produto, é a exceção. A migração para um VS Code mais novo é uma alteração revisada e separada, nunca parte de uma funcionalidade.

Um branch não pode alterar `ide/` junto com `framework/` ou `extension/`. Divida uma alteração assim em um branch para `ide/` e um branch para o resto, para que cada um siga a própria regra.

### Mensagens de commit

As mensagens de commit são escritas em inglês. No Facade Framework e no Facade Extension, o título é `<crate or module>: <what it does>`, como `daemon: …`, `panel: …`, `extension tests: …` ou `docs/extension: …`. O corpo diz pelo que a parte alterada é responsável, como ela se divide e que comportamento mudou, e cita os IDs das regras. Assim como o código e os comentários dele, uma mensagem diz o que o código faz: sem palavras de processo, como island, freeze, spec ou step, e sem links para arquivos de planejamento (ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

Este exemplo mostra apenas o formato; não é uma alteração real.

## Pull requests

- Abra o pull request para o `main` e informe:
  - o que muda e por quê, e os IDs das regras que ele implementa ou altera;
  - quais verificações você executou, com os resultados, e quais não pôde executar, como a suíte de integração em um sistema operacional que você não tem.
- A CI roda conforme os caminhos que um pull request altera: `Framework checks` para `framework/`; `Extension checks` para `extension/`, `framework/` e `docs/extension/`; `Extension Remote SSH` para o código do Facade Extension e do Facade Framework; e `CI acceptance shadow` para os dois produtos, a documentação deles e `ci/`. O Facade IDE não tem workflow de pull request, então execute você mesmo as verificações dele. Corrija o que falhar.
- Nada chega ao `main` sem revisão. O proprietário faz o merge de todo pull request e lança todas as versões.

## Localização

- O **Facade Extension** entrega todo texto que uma pessoa lê em inglês e em onze idiomas, `zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr` e `pl`, na mesma alteração que o código que exibe esse texto (DEV-18). Passe o texto por `vscode.l10n.t` ou por uma `%key%` do manifesto, execute `node scripts/l10n.mjs export`, traduza os textos novos em `extension/l10n/` e execute `node scripts/l10n.mjs check` (DEV-19). Facade Framework, Facade Extension, CLI, YOLO e os nomes das CLIs ficam sem tradução (DEV-20).
- O **Facade IDE** fala os mesmos onze idiomas por meio de pacotes de idiomas internos. O inglês do Facade está em `ide/locales/facade.i18n.en.json`, e a tradução de cada idioma, em `ide/locales/<folder>/facade.i18n.json`; `node build/lib/facade/checkTranslations.ts`, executado em `ide/`, verifica esses arquivos, como diz a [Localização da IDE](../../ide/localization.md).
- **Documentos do repositório:** [docs/locales/](../README.md) contém traduções do README, deste guia e da política de segurança. Elas seguem os arquivos em inglês, que prevalecem onde os dois diferirem.

## Licença

Ao contribuir, você concorda que as suas contribuições são licenciadas sob a [licença MIT](../../../LICENSE.txt) do projeto. Não há acordo de licença de contribuidor para assinar nem sign-off para adicionar.
