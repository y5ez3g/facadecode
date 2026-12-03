# 为 Facade Code 做贡献

> 本文是 [CONTRIBUTING.md](../../../CONTRIBUTING.md) 的译文。两者不一致时，以英文文件为准。

感谢你的帮助。Facade Code 是 VS Code 的多 Agent 编排器：它在你的代码旁边运行 Claude Code、Codex 等 Agent CLI，并让它们跨窗口、跨机器协同工作。它在 [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) 上公开开发，分为三个产品：

| 产品 | 简介 | 代码 |
| --- | --- | --- |
| Facade Framework | 在你的各台机器上运行 Agent CLI，提供给人和脚本使用的 `facade`，以及给 Agent 和应用使用的 `facade-mcp` | `framework/`，用 Rust 编写 |
| Facade Extension | 把这些 Agent 带进 VS Code：Agent 面板，以及各 Agent 的终端 | `extension/`，用 TypeScript 编写 |
| Facade IDE | VS Code 的一个分支版本，带有用于项目、worktree 和 Agent 团队的工作区栏，目前为预览版 | `ide/`，用 TypeScript 编写 |

本指南说明如何报告 bug 或提出建议、如何构建和测试每个产品，以及改动如何进入 `main`。安全漏洞请按 [SECURITY.md](SECURITY.md) 所述私下报告。编程 Agent 还要遵循 [AGENTS.md](../../../AGENTS.md)。

## Bug 和建议

issue 用于报告 bug 和提出建议。想了解 Facade Code 如何工作，请阅读 [README](README.md) 和[文档](../../README.md)；其中的错误也是 bug，与其他 bug 无异。

请先搜索[已有的 issue](https://github.com/y5ez3g/facadecode/issues)，再用 Bug report 或 Feature request 模板新建一个。在 Facade IDE 中，Help > Report Issue（帮助 > 报告问题）会新建一个 issue，并填好你的版本。

报告 bug 时，请写明：

- 你做了什么，预期是什么，实际发生了什么；
- 哪个产品、哪个版本（查看方法见下表），以及你的操作系统；
- 如果是 Agent 的问题，是哪个 Agent CLI、哪个版本；
- 能体现问题的日志行，并删去其中的令牌、密钥和其他私密信息。Facade Framework 把日志保存在你的 Facade home 中的 `framework/logs/` 里；Facade home 即 `~/.facade`，除非 `FACADE_HOME` 指定了其他文件夹。

| 产品 | 在哪里查看版本 |
| --- | --- |
| Facade Framework | `facade --version`，它会输出 `facade <build>`。Facade IDE 会安装一个同名命令；如果该命令在你的 PATH 中排在前面，你得到的则是 IDE 的发布版本，旁边附有其 VS Code 版本。 |
| Facade Extension | VS Code 的 Extensions（扩展）视图中 Facade Code 的版本 |
| Facade IDE | Help > About（帮助 > 关于） |

提建议时，请说明你想达成什么，而不只是你设想的改动。

Agent CLI 本身（例如 Claude Code 或 Codex）的问题归该 CLI 的厂商负责。如果 Facade Code 启动 CLI、读取 CLI 或向 CLI 输入的方式有误，请在这里报告。

## 构建与测试

每个产品都在自己的文件夹中独立构建。Facade Framework 和 Facade Extension 的测试是隔离的：它们使用临时的 Facade home 和编辑器配置文件，搭配假的 Agent CLI，因此绝不会动到你自己的 Agent、编辑器或 CLI 账户。手动试用构建结果时也请这样做：按 [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home) 所示使用临时的 Facade home，并使用新的编辑器文件夹。

### Facade Framework

用 [rustup](https://rustup.rs) 安装 Rust。在 `framework/` 中，`rustup toolchain install` 会安装 `rust-toolchain.toml` 所固定的版本。在 Windows 上，Rust 使用 MSVC 工具链构建。

```sh
cd framework
cargo build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # 在 Windows 上，于 PowerShell 中：scripts\test-all.ps1
```

`scripts/test-all.sh` 在它专属的临时文件夹中运行所有测试；只要有测试失败、写入主目录或遗留进程，它就会失败。[Framework 测试](../../framework/quality/testing.md#commands)介绍了其他检查，例如针对每个提交的构建检查和压力测试。

### Facade Extension

安装 Node 24，即 `extension/.nvmrc` 指定的版本。

```sh
cd extension
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # 在 Linux 上：xvfb-run -a npm run test:integration
```

`npm run package` 从 `extension/package.json` 中 `facadeFrameworkVersion` 指定的发布版本获取 Facade Framework 的程序；如果你的改动涉及 `framework/`，请设置 `FACADE_FRAMEWORK_PROGRAMS=source`，以便从中构建这些程序。集成测试套件运行 `VSCODE_EXECUTABLE` 指定的官方 VS Code，并使用它自己的配置文件和假的 CLI。在 Linux 和 Windows 上请设置这个变量；在 macOS 上，默认使用标准安装的 VS Code。[Extension 测试](../../extension/quality/testing.md#commands)中有详细说明。

### Facade IDE

安装 Node 24，即 `ide/.nvmrc` 指定的版本；安装时会拒绝其他主版本。

```sh
cd ide
npm install
cp node_modules/@vscode/codicons/dist/codicon.ttf src/vs/base/browser/ui/codicons/codicon/
npm run gulp compile-extensions
npm run transpile-client
./scripts/code.sh --user-data-dir=<new folder> --extensions-dir=<new folder>
```

安装之后需要执行一次 `cp` 和 `compile-extensions` 这两步：没有它们，每个图标都会显示为空白方框，内置扩展也无法激活。发起 pull request 之前，请运行下面的检查，以及覆盖你的改动的测试：

```sh
npm run valid-layers-check
npm run stylelint
npm run gulp -- hygiene
./scripts/test.sh --grep <pattern>
```

在 Windows 上，请使用带相同参数的 `scripts\code.bat`，以及 `scripts\test.bat`。[IDE 工程](../../ide/engineering.md#working-on-it)逐一解释了这些步骤，[IDE 发布](../../ide/release.md)介绍如何构建安装程序。

### 文档

在仓库根目录下，用 Python 3.12 运行 `python3 -B ci/check_docs.py`，它会检查文档中的每个相对链接是否都指向一个文件，以及代码引用的每个规则 ID 是否都有定义。仅涉及文档的改动运行这项检查，而不运行代码测试套件，除非它改动了代码会读取的页面：`docs/framework/spec/interfaces/` 中的 daemon 和 keeper API 页面（由 Facade Framework 的协议测试检查），或 `docs/process/ci-acceptance.md`（它必须与 `python3 -B ci/acceptance.py table` 的输出相同）。在 Windows 上，请用 Python 3.12 的 `python` 代替 `python3`，并以 `python -X utf8 -B ci/acceptance.py table` 运行表格命令。

## 进行改动

### 开始之前

- **行为以规范为起点。** 要改动行为，请先开一个 issue 讨论，或者指出该改动所实现的规则。Facade Framework 和 Facade Extension 以编号规则规定各自的行为，例如 `NET-12` 或 `PICK-3`，分别见 [docs/framework/](../../framework/README.md) 和 [docs/extension/](../../extension/README.md)。Facade IDE 的功能规范见 [docs/ide/](../../ide/)。
- **已发布的接口和已存储的数据，须先获得仓库所有者的批准。** 这包括 daemon 和 keeper 协议、数据库、ID，以及各产品保存的文件，如[兼容性审查](../../framework/islands/engineering.md#compatibility-contracts)所述（ENG-8）。
- **README 文件须先获得所有者的批准**，然后你才能新建、编辑、删除、翻译、重命名或移动其中任何一个，如 [README 审批](../../../AGENTS.md#readme-approval)规则所述。
- **依赖升级由所有者发起。** 如果改动需要新的或不同的依赖，要说明原因，并在同一个提交中带上相应的锁文件改动（DEV-6）。
- **保持简单。** 审查时会依据所有者的[产品原则](../../framework/islands/engineering.md#product-principles)：先把正常路径做到出色；只为安全漏洞或正常路径上的数据丢失增加复杂度；做出最简单的版本，压力测试失败后才做优化；不为没人见过的问题写代码，也不写测试。

### 规范、代码与测试同步

- 先修改该行为所属的规则，再修改引用它的页面，最后修改代码。文档与代码在同一次改动中修改（ENG-10）。
- 在代码注释、测试名称和提交信息中，引用改动所实现或修改的规则的 ID。已发布的 ID 永不复用。
- 单元测试随其覆盖的代码一起修改；修复已出现的 bug 时，要附上一个没有该修复就会失败的测试（ENG-17、DEV-21）。在 Facade IDE 中，每个改动都附带测试合入（[工程规则](../../ide/engineering.md#engineering-rules)）。测试失败时，先单独再运行一次，然后再下结论（ENG-22）。
- Facade Extension 在同一次改动中翻译所有供人阅读的文本，而 Facade IDE 的语言包遇到未翻译的文本会构建失败；参见[本地化](#本地化)。

### 分支与历史

从 `main` 拉出分支，命名为 `feature/<number>-<name>`，编号取任何本地或远程分支都未使用的下一个数字。`main` 只接受经过审查的 `--no-ff` 合并，因此每个 pull request 都以一个合并提交合入（[分支规范](../../ide/engineering.md#branch-discipline)）。至于分支自身的提交是什么样子，各产品有所不同。

在 Facade Framework 和 Facade Extension 中，分支是一条直线（[历史](../../framework/islands/engineering.md#history)）：

- 分支由 `main` 加上它所改动的每个岛各一个提交组成：没有合并提交，没有未完成的提交，合并时也不留下 `fixup!`（ENG-2）。岛（island）是代码中拥有自己接口的一部分，列在各产品的架构文档中（[Framework](../../framework/islands/architecture.md#islands)、[Extension](../../extension/islands/architecture.md#islands)）；对一个岛的改动就是一个提交。
- 在 `framework/` 中，每个提交都能成功构建，并且 Cargo 会让 `Cargo.lock` 保持原样（ENG-3）。对于改动了 `framework/` 的 pull request，CI 会构建其中的每个提交。
- 回应审查意见时，添加一个 `fixup! <title of the commit it fixes>` 提交，并在合并前用 `git rebase --autosquash <base>` 压缩这些 fixup。

在 Facade IDE 中，分支采用合并方式（[分支规范](../../ide/engineering.md#branch-discipline)）：

- 只合并，绝不 rebase，这样历史中能看出一个功能从哪里开始、在哪里结束。
- 把 Facade IDE 自己的文件放在一起；在 VS Code 的文件中添加可选的钩子，而不是改写其逻辑，这样合并较新版本 VS Code 的成本才能保持低廉。每个功能都有开关，关闭时就是原版 VS Code；工作区是例外，它就是产品本身。升级到较新的 VS Code 是一项独立的、需经审查的改动，绝不作为某个功能的一部分。

一个分支不得同时改动 `ide/` 和 `framework/` 或 `extension/`。请把这样的改动拆成两个分支：一个改 `ide/`，另一个改其余部分，以便各自遵循自己的规则。

### 提交信息

提交信息使用英文。对 Facade Framework 和 Facade Extension 来说，标题格式为 `<crate or module>: <what it does>`，例如 `daemon: …`、`panel: …`、`extension tests: …` 或 `docs/extension: …`。正文说明被改动的部分负责什么、如何拆分、哪些行为发生了变化，并引用规则 ID。和代码及其注释一样，提交信息说明代码做什么：不用流程类词语，例如 island、freeze、spec 或 step，也不放规划文件的链接（ENG-4）。

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

这个示例只展示格式，并不是真实的改动。

## Pull request

- 向 `main` 发起 pull request，并写明：
  - 改了什么、为什么改，以及它实现或修改的规则的 ID；
  - 你运行了哪些检查及其结果，以及哪些检查你无法运行，例如在你没有的操作系统上运行集成测试套件。
- CI 根据 pull request 改动的路径运行：`Framework checks` 对应 `framework/`；`Extension checks` 对应 `extension/`、`framework/` 和 `docs/extension/`；`Extension Remote SSH` 对应 Facade Extension 和 Facade Framework 的代码；`CI acceptance shadow` 对应这两个产品、它们的文档和 `ci/`。Facade IDE 没有针对 pull request 的工作流，因此请自己运行它的检查。如有失败，请修复。
- 未经审查的内容不会进入 `main`。每个 pull request 都由所有者合并，每次发布也都由所有者完成。

## 本地化

- **Facade Extension** 以英文和十一种语言（`zh-cn`、`zh-tw`、`pt-br`、`es`、`ru`、`de`、`ja`、`fr`、`ko`、`tr` 和 `pl`）提供所有供人阅读的文本，并与输出这些文本的代码放在同一次改动中（DEV-18）。文本要通过 `vscode.l10n.t` 或清单中的 `%key%` 输出；然后运行 `node scripts/l10n.mjs export`，在 `extension/l10n/` 中翻译新文本，再运行 `node scripts/l10n.mjs check`（DEV-19）。Facade Framework、Facade Extension、CLI、YOLO 以及各 CLI 的名称不翻译（DEV-20）。
- **Facade IDE** 通过内置语言包支持同样的十一种语言。Facade 的英文文本在 `ide/locales/facade.i18n.en.json` 中，各语言的译文在 `ide/locales/<folder>/facade.i18n.json` 中；在 `ide/` 中运行 `node build/lib/facade/checkTranslations.ts` 会检查它们，如 [IDE 本地化](../../ide/localization.md)所述。
- **仓库文档：** [docs/locales/](../README.md) 存放 README、本指南和安全策略的译文。译文跟随英文文件，两者不一致时以英文文件为准。

## 许可证

参与贡献即表示你同意你的贡献按本项目的 [MIT 许可证](../../../LICENSE.txt)授权。无需签署贡献者许可协议，也无需添加 sign-off。
