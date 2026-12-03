<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**VS Code 的多 Agent 编排器。**

在同一个 IDE 窗口中运行各 Agent 自己的 CLI、编辑代码并审查变更。使用你自己的账户和订阅，让 Agent 跨窗口和跨机器协作。

[![官网: facadecode.com](https://img.shields.io/badge/%E5%AE%98%E7%BD%91-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: 安装](https://img.shields.io/badge/VS%20Code%20Marketplace-%E5%AE%89%E8%A3%85-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: 安装](https://img.shields.io/badge/Open%20VSX-%E5%AE%89%E8%A3%85-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: 下载 IDE](https://img.shields.io/badge/Releases-%E4%B8%8B%E8%BD%BD%20IDE-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: 报告问题](https://img.shields.io/badge/Issues-%E6%8A%A5%E5%91%8A%E9%97%AE%E9%A2%98-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · **简体中文** · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![在 facadecode.com 观看 2 分钟演示](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## 安装

```sh
code --install-extension facade.facadecode
```

也可以从 [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) 或 [Open VSX](https://open-vsx.org/extension/facade/facadecode) 安装 **Facade Code**。请在桌面版 VS Code 中使用。macOS、Linux 和 Windows 均提供 x64 和 arm64 安装包。

扩展随附 Facade Framework。请在实际运行 Agent 的机器上安装所需的 CLI，并按 CLI 的要求登录。参见[支持的 CLI 类型](../../../extension/README.md#supported-agent-clis)。

> **在 CLI 允许的情况下，Agent 默认无需确认即可运行。** 在运行 Agent 的机器上关闭 `yolo`，即可使用 CLI 自己的确认提示和沙箱。每次启动或恢复时都会读取当前设置。参见[扩展安装说明](../../../extension/README.md#install)。

## Agent Panel

**在同一个窗口里编辑代码、操作 Agent。**

Facade Code 在编辑器的终端标签页中运行各 Agent 自己的 CLI，沿用该 CLI 的工具和账号。面板会根据当前筛选条件显示 Facade Code 管理的运行中 Agent。

- **从卡片打开终端。** 关闭终端标签页后，Agent 会继续运行。关闭已 Pin 的标签页还会取消该 Agent 在工作区中的 Pin。点击卡片即可重新打开终端。
- **查看 Agent 状态。** 卡片显示运行状态、需要处理的事项或错误，也可能显示最近一次输入。打开详情可以看到会话名称或终端标题、Agent 地址、启动时间和位置。重新加载窗口时，Agent 会继续运行。
- **选择文件夹和工作树。** 选择文件夹运行 Agent，也可以新建 Git 工作树来隔离改动。通过 **Pin** 记录要还原的 Agent，重新打开工作区时可打开它的终端或尝试恢复会话。没有保存会话的 Pin 可能会使用当前 CLI 条目启动一个新 Agent。要继续已保存的会话，请选择 **Resume Agent...**。参见 [Pin 和 Resume 的工作方式](../../../extension/GUIDE.md#resume-and-pin)。

## Agent Use

**让 Agent 分派任务并相互协作。**

受支持的 CLI 连接到 Facade 的 MCP 工具后，Agent 就可以启动其他 Agent。对于可达范围内的 Agent，还可以查找、停止、收发消息，以及读取或操作它们的终端。

- **启动 Agent。** 让一个 Agent 为另一个 Agent 选择已配置的 CLI、可连接的机器、文件夹或新建工作树，并交代第一项任务。
- **发送消息。** Facade Code 会一次性粘贴整条消息。有尚未发送的内容或待回答的提示时，会等输入区空出来。如果最终无法发送，会报告失败。你可以在终端用 `facade send` 发送消息，也可以等待与这条消息关联的回复。
- **协助等待中的 Agent。** 可以查看它的终端并输入答案。当子 Agent 在登录等 Facade Code 可识别的提示上等待回应达 30 秒，或持续处于错误状态达 30 秒时，Facade Code 会通知启动它的 Agent。

## Agent Mesh

**让不同窗口和机器上的 Agent 一起工作。**

共用同一个 Facade home 目录的窗口会读取同一份 Framework Agent 记录。要与其他机器上的 Agent 协作，请通过 **管理机器...** 建立连接。

- **在窗口之间协作。** 默认的 **自动** 筛选显示与当前工作区关联的 Agent。**全部** 显示可连接机器上由 Facade Code 管理的运行中 Agent。启用 `yolo` 时，Agent 可以操作其 Framework 能够访问的 Agent。关闭后，Agent 只能访问同一创建树中的 Agent。
- **使用远程工作区。** 在 [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh) 窗口中，工作区扩展运行在 SSH 主机上，使用那台主机的文件、工具和账号。要访问另一台机器，请从工作区主机建立 Facade 连接。连接的机器可以运行 Facade Framework 和你选用的 CLI，无需安装 VS Code。参见[连接机器的步骤](../../../extension/GUIDE.md#machines-and-remote-windows)。
- **通过手机协调。** 使用 [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control) 将 Claude 移动端 App 连接到计算机上的 Claude Code 会话。该会话可以通过 Facade Code 协调其他 Agent，并将进度汇报到你的手机。

<sub>Remote Control 需要受支持的 Claude Code 版本、符合条件的订阅以及完整范围的登录。详见其[设置要求](https://code.claude.com/docs/en/remote-control#requirements)。</sub>

## Facade Code IDE (Preview)

**多项目。单窗口。**

在专属工作区栏中组织项目、功能分支的工作树和 Agent 团队。在项目之间切换时，相应的文件和终端会随之切换，Agent 在后台继续工作。

下载 IDE 预览版：[macOS (Apple 芯片, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [所有发布版本](https://github.com/y5ez3g/facadecode/releases)

该 IDE 是 VS Code 的一个分支版本，与现有编辑器并行安装且不共享任何内容：设置、扩展和 `facade` 命令完全独立。其扩展来自 [Open VSX](https://open-vsx.org)；少数专有 Microsoft 扩展（如 Remote Development 和 C/C++）仅在官方 Microsoft 构建版本中运行。架构与规范见 [`docs/ide/`](../../ide/)。

## 从源码构建

- **扩展：**将 [`extension/AGENTS.md`](../../../extension/AGENTS.md) 提供给你的编程 Agent 即可构建安装包。
- **IDE：**将 [`docs/ide/RELEASE.md`](../../ide/release.md) 提供给你的编程 Agent 即可构建应用程序。

关于贡献指南和分支规范，请参阅 [`CONTRIBUTING.md`](CONTRIBUTING.md) 和 [`docs/ide/ENGINEERING.md`](../../ide/engineering.md)。

## 反馈

- **问题与建议：**[GitHub Issues](https://github.com/y5ez3g/facadecode/issues)，或在 IDE 中选择 **Help > Report Issue（帮助 > 报告问题）**。
- **安全漏洞：**请根据 [`SECURITY.md`](SECURITY.md) 进行私密汇报。

## 许可证

采用 MIT 许可证，见 [`LICENSE.txt`](../../../LICENSE.txt)。IDE 是 VS Code 的分支，VS Code 的 MIT 声明保留在 [`ide/LICENSE.txt`](../../../ide/LICENSE.txt) 中。

<sub>Facade Code 是一款独立产品，与所示第三方工具的提供商没有关联、赞助或认可关系。所有第三方商标和徽标均归其各自所有者所有。</sub>
