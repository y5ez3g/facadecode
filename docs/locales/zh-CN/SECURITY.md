# 安全策略

> 本文是 [SECURITY.md](../../../SECURITY.md) 的译文。两者不一致时，以英文文件为准。

本策略说明在 Facade Code 中什么算作安全漏洞、如何报告，以及报告之后会发生什么。Facade Code 的三个产品——Facade Framework、Facade Extension 和 Facade IDE——在 [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) 上公开开发。

**请不要通过公开的 issue 或 pull request 报告安全漏洞。** 请按[报告漏洞](#报告漏洞)所述私下报告。

## 范围

本策略涵盖由本仓库构建和发布的 Facade Code 产品：

- Facade Framework：`facade` 和 `facade-mcp` 程序、它们运行的服务，以及它们的安装脚本；
- Facade Extension：工作区扩展及其 Window Component（Facade Code 窗口组件），发布于 VS Code Marketplace、Open VSX 和 GitHub Releases；
- Facade IDE，包括它所附带的 VS Code 代码；
- 构建、签名和发布它们的工作流，以及提供 `facadecode.com/install.sh`、`facadecode.com/install.ps1`、`facadecode.com/facade-framework-version.txt` 和 `facadecode.com/releases/` 下各文件的发布镜像。

facadecode.com 网站的其余部分不在范围内。

如果某个问题能让人做到产品规范所说做不到的事，请报告它；这些规范首先是 Facade Framework 的[安全模型](../../framework/spec/security.md)。例如：

- 另一个操作系统用户能访问你的 Facade 服务、这些服务的套接字或管道，或者你的 Agent 的运行文件；
- 某个 Agent、Guest 或其他 MCP 客户端以另一个 Agent 的身份行事，或在 YOLO 关闭时通过 Facade 的工具触达其创建树之外的 Agent；
- 运行令牌或其他凭据被保存或显示在安全模型所说它绝不会出现的地方，例如数据存储、启动说明或日志；
- `facade machine` 添加或删除了不属于 Facade 自己的 `authorized_keys` 行；
- Facade Extension 的面板把来自 CLI、Agent 或文件夹的文字显示为 HTML 或命令链接，而不是纯文本，或者加载了其自身打包文件以外的任何内容；
- Facade Extension 不经由 Facade Framework 而把数据发送到你的机器之外；
- 已发布的文件与发布工作流构建并检查过的文件不同。

以下是有文档记载的设计，而不是漏洞，安全模型的[未做的事](../../framework/spec/security.md#not-done)和[为什么这样运作](../../framework/spec/security.md#why-it-works-this-way)对此有说明：

- **YOLO 默认开启。** Agent 运行时没有其 CLI 的确认提示，任何 Agent 都能对 Facade Code 可触达的每个受管 Agent 进行查找、发消息、停止、读取和输入。Agent 正是这样协同工作的。在你的 Facade home 的 `facade.json` 中关闭 `yolo`，即可保留各 CLI 自己的确认机制和沙箱，并把每个 Agent 限制在它自己的创建树内。
- **关闭 YOLO 并不等于沙箱。** 它限制的是 Facade 的工具。能运行命令的 CLI 仍然可以运行 `facade`，而这个命令以你的身份行事。
- **以你的操作系统用户身份运行的代码。** 操作系统用户就是边界：任何以你的身份运行的进程都能打开 Facade 的服务并读取其运行文件。
- **已连接的机器。** 你连接的机器彼此完全信任，程度与它们的 SSH 登录相同；`facade machine add` 安装的密钥允许完整登录。
- **第三方软件。** Claude Code、Codex 等 Agent CLI、VS Code、其他扩展以及依赖项由各自的厂商负责：其中的问题请向厂商报告。如果 Facade Code 让问题变得可被利用，或附带了受影响的版本，请在这里报告。

已知但尚未定案的弱点列在安全模型的[不一致之处与待决问题](../../framework/spec/security.md#inconsistencies-and-open-questions)中，例如命令行中的运行令牌。如果你对其中某一项能展示的内容多于那里所列，请报告它。

## 受支持的版本

安全修复会随每个受影响产品的新版本发布。只有最新的稳定版本受支持；GitHub 上的 Pre-release 是供测试的候选版本。

| 产品 | 受支持的版本 | 发布渠道 |
| --- | --- | --- |
| Facade Framework | 最新的稳定版本 | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases)，也通过其安装脚本发布 |
| Facade Extension | 最新的稳定版本 | VS Code Marketplace、Open VSX 和 GitHub Releases |
| Facade IDE（预览版） | 最新的稳定版本 | GitHub Releases |

每个 Facade Extension 包都附带其清单所指定的 Facade Framework 版本，因此 Facade Extension 的用户会通过新的 Facade Extension 版本获得 Facade Framework 的修复。

## 报告漏洞

请通过 GitHub 私下报告：打开仓库的[漏洞报告表单](https://github.com/y5ez3g/facadecode/security/advisories/new)，或在其[安全公告](https://github.com/y5ez3g/facadecode/security/advisories)页面上选择 **Report a vulnerability**。只有你、仓库所有者以及所有者请来协助的人能阅读该报告。

请尽可能提供以下内容：

- 产品和版本（查看方法见 [Bug 和建议](CONTRIBUTING.md#bug-和建议)），以及你的操作系统；
- 攻击者能做什么，以及他们事先需要什么，例如能访问你的机器或你的操作系统账户；
- 如何复现，越简短越好；如果有概念验证，请一并提供；
- 它所依赖的设置，例如 YOLO 是否开启、运行了哪些 Agent CLI、连接了哪些机器；
- 如果是存在漏洞的依赖项或 VS Code 代码：哪个版本附带了它，以及 Facade Code 如何触及它。

请不要包含真实的令牌、密钥和他人的数据。

## 后续流程

1. **你会收到首次回复**，回复会在 7 天内出现在报告中。如果到那时仍未收到任何消息，请在报告中再次评论；如果这条评论仍无人回复，请开一个 issue，说明有一份报告正在等待回复，并且不要在其中写入漏洞的任何细节。
2. **所有者会与你一起评估报告**：它是否属于漏洞、严重程度如何、影响哪些版本。如果它不是漏洞，你会被告知原因。
3. **修复会在私下准备**，并在每个受影响产品的新版本中发布。目标是在你报告后的 90 天内发布。
4. **修复和安全公告会一起公开**，时间是在有版本包含该修复之后。参见[披露与安全公告](#披露与安全公告)。

## 披露与安全公告

Facade Code 遵循协调披露：在漏洞的安全公告发布之前，请不要公开该漏洞。如果在你报告后的 90 天内没有任何版本修复它，所有者会与你商定一个公开日期。

安全公告会列出受影响的版本和已修复的版本，适用时还会附上 CVE ID；CVE ID 由所有者向 GitHub（一家 CVE 编号机构）申请。已发布的安全公告位于仓库的[安全公告](https://github.com/y5ez3g/facadecode/security/advisories)页面，发布说明会把安全修复列在最前面。

## 安全港

如果你依照本策略善意地研究并报告漏洞，所有者不会因此对你采取法律行动。善意是指你：

- 只在属于你的、或你有权使用的机器、账户和 Agent 上测试；
- 在临时的 Facade home 中进行实验，绝不针对他人的 Agent、机器或数据；
- 证实漏洞后即停止，并且不保留你接触到的任何不属于你的东西；
- 在该漏洞的安全公告发布或你们商定的日期到来之前，不公开该漏洞。

## 致谢

安全公告会将你列为报告者以示致谢，除非你要求不具名。
