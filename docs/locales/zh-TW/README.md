<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**VS Code 的多 Agent 編排器。**

在同一個 IDE 視窗中執行各 Agent 本身的 CLI、編輯程式碼並審查變更。使用你自己的帳戶與訂閱，讓 Agent 跨視窗和跨機器共同協作。

[![官網: facadecode.com](https://img.shields.io/badge/%E5%AE%98%E7%B6%B2-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: 安裝](https://img.shields.io/badge/VS%20Code%20Marketplace-%E5%AE%89%E8%A3%9D-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: 安裝](https://img.shields.io/badge/Open%20VSX-%E5%AE%89%E8%A3%9D-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: 下載 IDE](https://img.shields.io/badge/Releases-%E4%B8%8B%E8%BC%89%20IDE-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: 回報問題](https://img.shields.io/badge/Issues-%E5%9B%9E%E5%A0%B1%E5%95%8F%E9%A1%8C-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · **繁體中文** · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![在 facadecode.com 觀看 2 分鐘示範](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## 安裝

```sh
code --install-extension facade.facadecode
```

也可以從 [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) 或 [Open VSX](https://open-vsx.org/extension/facade/facadecode) 安裝 **Facade Code**。請使用桌面版 VS Code。macOS、Linux 和 Windows 都提供 x64 和 arm64 安裝套件。

擴充套件隨附 Facade Framework。請在實際執行 Agent 的機器上安裝所需的 CLI，並依 CLI 的要求登入。請參閱[支援的 CLI 類型](../../../extension/README.md#supported-agent-clis)。

> **在 CLI 允許的情況下，Agent 預設無須確認即可執行。** 在執行 Agent 的機器上關閉 `yolo`，就能使用 CLI 本身的確認提示和沙箱。每次啟動或繼續執行時都會讀取目前的設定。請參閱[擴充套件安裝說明](../../../extension/README.md#install)。

## Agent Panel

**在同一個視窗編輯程式碼和操作 Agent。**

Facade Code 在編輯器的終端機分頁中執行各 Agent 本身的 CLI，沿用該 CLI 的工具與帳戶。面板會依目前的篩選條件顯示 Facade Code 所管理且正在執行的 Agent。

- **從資訊卡開啟終端機。** 關閉終端機分頁後，Agent 會繼續運作。關閉已 Pin 的分頁也會取消該 Agent 在工作區中的 Pin。按一下資訊卡即可重新開啟終端機。
- **查看 Agent 狀態。** 資訊卡顯示運作狀態、需要處理的事項或錯誤，也可能顯示最近一次輸入。開啟詳細資料可查看工作階段名稱或終端機標題、Agent 位址、啟動時間和位置。重新載入視窗時，Agent 會繼續運作。
- **選擇資料夾和工作樹。** 在選定的資料夾執行 Agent，或建立 Git 工作樹來隔離變更。使用 **Pin** 記住要還原的 Agent，重新開啟工作區時即可開啟終端機或嘗試還原工作階段。沒有已儲存工作階段的 Pin 可能會依目前的 CLI 項目啟動新的 Agent。若要繼續已儲存的工作階段，請選取 **Resume Agent...**。請參閱 [Pin 和 Resume 的運作方式](../../../extension/GUIDE.md#resume-and-pin)。

## Agent Use

**讓 Agent 分派工作並彼此協作。**

支援的 CLI 連接到 Facade 的 MCP 工具後，Agent 就能啟動其他 Agent。對於可存取的 Agent，也能尋找、停止、收發訊息，以及讀取或操作它們的終端機。

- **啟動 Agent。** 讓一個 Agent 為另一個 Agent 選擇已設定的 CLI、可連線的機器、資料夾或新建工作樹，並交代第一項工作。
- **傳送訊息。** Facade Code 會一次貼上整則訊息。若有尚未傳送的文字或待回應的提示，會等輸入區清空後再傳送。如果最後無法傳送，會回報失敗。你可以在終端機使用 `facade send` 傳送訊息，也可以等候對應的回覆。
- **協助等候中的 Agent。** 你可以查看它的終端機，或輸入答案。當子 Agent 在登入等 Facade Code 可辨識的提示上等候回應達 30 秒，或持續處於錯誤狀態達 30 秒時，Facade Code 會通知啟動它的 Agent。

## Agent Mesh

**讓不同視窗和機器上的 Agent 一起工作。**

共用同一個 Facade home 資料夾的視窗會讀取同一份 Framework Agent 記錄。若要與其他機器上的 Agent 協作，請透過 **管理機器...** 建立連線。

- **跨視窗協作。** 預設的 **自動** 篩選會顯示與目前工作區相關的 Agent。**全部** 會顯示可連線的機器上由 Facade Code 管理且正在執行的 Agent。開啟 `yolo` 時，Agent 可以操作其 Framework 可存取的 Agent。關閉後，Agent 只能存取同一個啟動樹中的 Agent。
- **使用遠端工作區。** 在 [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh) 視窗中，工作區擴充套件會在 SSH 主機上執行，並使用該主機的檔案、工具和帳戶。若要存取另一台機器，請從工作區主機建立 Facade 連線。連線的機器可以執行 Facade Framework 和你選用的 CLI，無須安裝 VS Code。請參閱[連線至機器的步驟](../../../extension/GUIDE.md#machines-and-remote-windows)。
- **透過手機協調。** 使用 [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control) 將 Claude 行動端 App 連接到電腦上的 Claude Code 工作階段。該工作階段可以透過 Facade Code 協調其他 Agent，並將進度回報到你的手機。

<sub>Remote Control 需要受支援的 Claude Code 版本、符合資格的訂閱以及完整範圍的登入。詳見其[設定需求](https://code.claude.com/docs/en/remote-control#requirements)。</sub>

## Facade Code IDE (Preview)

**多專案。單視窗。**

在專屬工作區列中整理專案、功能分支的工作樹和 Agent 團隊。在專案之間切換時，相關檔案與終端機會隨之切換，Agent 在背景繼續運作。

下載 IDE 預覽版：[macOS (Apple 晶片, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [所有版本](https://github.com/y5ez3g/facadecode/releases)

該 IDE 是 VS Code 的分支版本，與現有編輯器並行安裝且不共用任何內容：設定、擴充套件與 `facade` 命令完全獨立。其擴充套件來自 [Open VSX](https://open-vsx.org)；少數專有 Microsoft 擴充套件（例如 Remote Development 與 C/C++）僅在官方 Microsoft 組建版本中執行。架構與規格見 [`docs/ide/`](../../ide/)。

## 從原始碼建置

- **擴充套件：**將 [`extension/AGENTS.md`](../../../extension/AGENTS.md) 提供給你的程式設計 Agent 即可建置封裝套件。
- **IDE：**將 [`docs/ide/RELEASE.md`](../../ide/release.md) 提供給你的程式設計 Agent 即可建置應用程式。

關於貢獻指南與分支規範，請參閱 [`CONTRIBUTING.md`](CONTRIBUTING.md) 與 [`docs/ide/ENGINEERING.md`](../../ide/engineering.md)。

## 回饋

- **問題與建議：**[GitHub Issues](https://github.com/y5ez3g/facadecode/issues)，或在 IDE 中選取 **Help > Report Issue（說明 > 回報問題）**。
- **安全性漏洞：**請根據 [`SECURITY.md`](SECURITY.md) 進行私密回報。

## 授權條款

採用 MIT 授權條款，見 [`LICENSE.txt`](../../../LICENSE.txt)。IDE 是 VS Code 的分支，VS Code 的 MIT 聲明保留在 [`ide/LICENSE.txt`](../../../ide/LICENSE.txt) 中。

<sub>Facade Code 為獨立產品，與所展示的第三方工具提供商沒有關聯、贊助或背書關係。所有第三方商標與標誌均屬其各自擁有者所有。</sub>
