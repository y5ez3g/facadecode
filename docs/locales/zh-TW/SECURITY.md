# 安全性政策

> 本文是 [SECURITY.md](../../../SECURITY.md) 的翻譯。兩者不一致時，以英文檔案為準。

本政策說明在 Facade Code 中什麼算是安全性漏洞、如何回報，以及回報之後會發生什麼事。Facade Code 的三個產品——Facade Framework、Facade Extension 與 Facade IDE——在 [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) 上公開開發。

**請不要透過公開的 issue 或 pull request 回報安全性漏洞。** 請依[回報漏洞](#回報漏洞)所述私下回報。

## 範圍

本政策涵蓋由本儲存庫建置與發布的 Facade Code 產品：

- Facade Framework：`facade` 與 `facade-mcp` 程式、它們執行的服務，以及它們的安裝指令碼；
- Facade Extension：工作區擴充套件及其 Window Component（Facade Code 視窗元件），發布於 VS Code Marketplace、Open VSX 與 GitHub Releases；
- Facade IDE，包括它所隨附的 VS Code 程式碼；
- 建置、簽署與發布它們的工作流程，以及提供 `facadecode.com/install.sh`、`facadecode.com/install.ps1`、`facadecode.com/facade-framework-version.txt` 與 `facadecode.com/releases/` 底下檔案的發布鏡像。

facadecode.com 網站的其餘部分不在範圍內。

如果某個問題能讓人做到產品規格所說做不到的事，請回報它；這些規格首先是 Facade Framework 的[安全模型](../../framework/spec/security.md)。例如：

- 其他作業系統使用者能存取你的 Facade 服務、這些服務的通訊端或管道，或你的 Agent 的執行期檔案；
- 某個 Agent、Guest 或其他 MCP 用戶端以另一個 Agent 的身分行事，或在 YOLO 關閉時透過 Facade 的工具觸及其建立樹之外的 Agent；
- 執行權杖或其他認證資訊被保存或顯示在安全模型所說它絕不會出現的地方，例如資料存放區、啟動說明或記錄；
- `facade machine` 新增或移除了不屬於 Facade 自己的 `authorized_keys` 行；
- Facade Extension 的面板將來自 CLI、Agent 或資料夾的文字顯示為 HTML 或命令連結，而非純文字，或載入了自身打包檔案以外的任何內容；
- Facade Extension 不經由 Facade Framework 而將資料傳送到你的機器之外；
- 已發布的檔案與發布工作流程所建置並檢查過的檔案不同。

以下是有文件記載的設計，而非漏洞，安全模型的[未做的事](../../framework/spec/security.md#not-done)與[為什麼這樣運作](../../framework/spec/security.md#why-it-works-this-way)對此有所說明：

- **YOLO 預設開啟。** Agent 執行時不會出現其 CLI 的確認提示，任何 Agent 都能對 Facade Code 可觸及的每個受管理 Agent 進行尋找、傳送訊息、停止、讀取與輸入。Agent 正是這樣協同工作的。在你的 Facade home 的 `facade.json` 中關閉 `yolo`，即可保留各 CLI 本身的確認機制與沙箱，並將每個 Agent 限制在它自己的建立樹之內。
- **關閉 YOLO 並不等於沙箱。** 它限制的是 Facade 的工具。能執行命令的 CLI 仍然可以執行 `facade`，而這個命令會以你的身分行事。
- **以你的作業系統使用者身分執行的程式碼。** 作業系統使用者就是邊界：任何以你的身分執行的處理程序，都能開啟 Facade 的服務並讀取其執行期檔案。
- **已連線的機器。** 你連線的機器彼此完全信任，程度與它們的 SSH 登入相同；`facade machine add` 安裝的金鑰允許完整登入。
- **第三方軟體。** Claude Code、Codex 等 Agent CLI、VS Code、其他擴充套件與相依套件，由各自的廠商負責：其中的問題請回報給廠商。若 Facade Code 讓問題變得可被利用，或隨附了受影響的版本，請在這裡回報。

已知但尚未定案的弱點列在安全模型的[不一致之處與未決問題](../../framework/spec/security.md#inconsistencies-and-open-questions)中，例如命令列上的執行權杖。若你對其中某一項能展示的內容多於該處所列，請回報它。

## 支援的版本

安全性修正會隨每個受影響產品的新版本發布。只有最新的穩定版本受支援；GitHub 上的 Pre-release 是供測試用的候選版本。

| 產品 | 支援的版本 | 發布管道 |
| --- | --- | --- |
| Facade Framework | 最新的穩定版本 | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases)，也透過其安裝指令碼發布 |
| Facade Extension | 最新的穩定版本 | VS Code Marketplace、Open VSX 與 GitHub Releases |
| Facade IDE（預覽版） | 最新的穩定版本 | GitHub Releases |

每個 Facade Extension 套件都隨附其資訊清單所指定的 Facade Framework 版本，因此 Facade Extension 的使用者會透過新的 Facade Extension 版本取得 Facade Framework 的修正。

## 回報漏洞

請透過 GitHub 私下回報：開啟儲存庫的[漏洞回報表單](https://github.com/y5ez3g/facadecode/security/advisories/new)，或在其[安全性公告](https://github.com/y5ez3g/facadecode/security/advisories)頁面上選擇 **Report a vulnerability**。只有你、儲存庫擁有者以及擁有者請來協助的人，才能閱讀這份報告。

請盡可能提供下列資訊：

- 產品與版本（查看方式見 [Bug 與建議](CONTRIBUTING.md#bug-與建議)），以及你的作業系統；
- 攻擊者能做什麼，以及他們事先需要具備什麼，例如能存取你的機器或你的作業系統帳戶；
- 如何重現，越精簡越好；若有概念驗證，請一併提供；
- 它所依賴的設定，例如 YOLO 是否開啟、執行了哪些 Agent CLI、連線了哪些機器；
- 如果是有漏洞的相依套件或 VS Code 程式碼：哪個版本隨附了它，以及 Facade Code 如何觸及它。

請勿附上真實的權杖、金鑰與他人的資料。

## 後續流程

1. **你會收到首次回覆**，回覆會在 7 天內出現在報告中。如果到時仍未收到任何消息，請在報告中再次留言；如果這則留言仍無人回覆，請開一個 issue，說明有一份報告正在等待回覆，並且不要在其中寫入漏洞的任何細節。
2. **擁有者會與你一起評估報告**：它是否屬於漏洞、嚴重程度如何，以及影響哪些版本。如果它不是漏洞，你會得知原因。
3. **修正會在私下準備**，並在每個受影響產品的新版本中發布。目標是在你回報後的 90 天內發布。
4. **修正與安全性公告會一起公開**，時間是在有版本包含該修正之後。請參閱[揭露與安全性公告](#揭露與安全性公告)。

## 揭露與安全性公告

Facade Code 遵循協調揭露：在漏洞的安全性公告發布之前，請勿公開該漏洞。如果在你回報後的 90 天內沒有任何版本修正它，擁有者會與你議定一個公開日期。

安全性公告會列出受影響的版本與已修正的版本，適用時也會附上 CVE ID；CVE ID 由擁有者向 GitHub（一個 CVE 編號機構）申請。已發布的安全性公告位於儲存庫的[安全性公告](https://github.com/y5ez3g/facadecode/security/advisories)頁面，發行說明則會把安全性修正列在最前面。

## 安全港

如果你依照本政策出於善意研究並回報漏洞，擁有者不會因此對你採取法律行動。善意是指你：

- 只在屬於你的、或你獲准使用的機器、帳戶與 Agent 上測試；
- 在臨時的 Facade home 中進行實驗，絕不針對他人的 Agent、機器或資料；
- 證實漏洞後即停止，並且不保留你接觸到的任何不屬於你的東西；
- 在該漏洞的安全性公告發布或你們議定的日期到來之前，不公開該漏洞。

## 致謝

安全性公告會將你列為回報者以表感謝，除非你要求不具名。
