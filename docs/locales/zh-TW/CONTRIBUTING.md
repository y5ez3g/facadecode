# 為 Facade Code 做出貢獻

> 本文是 [CONTRIBUTING.md](../../../CONTRIBUTING.md) 的翻譯。兩者不一致時，以英文檔案為準。

感謝你的協助。Facade Code 是 VS Code 的多 Agent 編排器：它在你的程式碼旁執行 Claude Code、Codex 等 Agent CLI，並讓它們跨視窗、跨機器共同協作。它在 [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) 上公開開發，分為三個產品：

| 產品 | 簡介 | 程式碼 |
| --- | --- | --- |
| Facade Framework | 在你的各台機器上執行 Agent CLI，提供給人與指令碼使用的 `facade`，以及給 Agent 與應用程式使用的 `facade-mcp` | `framework/`，以 Rust 撰寫 |
| Facade Extension | 將這些 Agent 帶進 VS Code：Agent 面板，以及各 Agent 的終端機 | `extension/`，以 TypeScript 撰寫 |
| Facade IDE | VS Code 的分支版本，具備用於專案、worktree 與 Agent 團隊的工作區列，目前為預覽版 | `ide/`，以 TypeScript 撰寫 |

本指南說明如何回報 bug 或提出建議、如何建置與測試各個產品，以及變更如何進入 `main`。安全性漏洞請依 [SECURITY.md](SECURITY.md) 所述私下回報。程式設計 Agent 另須遵循 [AGENTS.md](../../../AGENTS.md)。

## Bug 與建議

issue 用於回報 bug 與提出建議。想了解 Facade Code 如何運作，請閱讀 [README](README.md) 與[文件](../../README.md)；其中的錯誤也是 bug，與其他 bug 無異。

請先搜尋[現有的 issue](https://github.com/y5ez3g/facadecode/issues)，再使用 Bug report 或 Feature request 範本開一個新的 issue。在 Facade IDE 中，Help > Report Issue（說明 > 回報問題）會開啟一個新的 issue，並填好你的版本。

回報 bug 時，請寫明：

- 你做了什麼、預期會怎樣，以及實際發生了什麼；
- 哪個產品、哪個版本（查看方式見下表），以及你的作業系統；
- 如果是 Agent 的問題，是哪個 Agent CLI、哪個版本；
- 能顯示問題的記錄行，並移除其中的權杖、金鑰與其他私人資訊。Facade Framework 將記錄檔存放在你的 Facade home 內的 `framework/logs/`；Facade home 即 `~/.facade`，除非 `FACADE_HOME` 指定了其他資料夾。

| 產品 | 版本查看位置 |
| --- | --- |
| Facade Framework | `facade --version`，會輸出 `facade <build>`。Facade IDE 會安裝一個同名的命令；如果它在你的 PATH 中排在前面，你得到的則會是 IDE 的發行版本，旁邊附上其 VS Code 版本。 |
| Facade Extension | VS Code 的 Extensions（延伸模組）檢視中 Facade Code 的版本 |
| Facade IDE | Help > About（說明 > 關於） |

提出建議時，請說明你想完成什麼，而不只是你心中設想的變更。

Agent CLI 本身（例如 Claude Code 或 Codex）的問題歸該 CLI 的廠商負責。如果 Facade Code 啟動 CLI、讀取 CLI 或向 CLI 輸入的方式有誤，請在這裡回報。

## 建置與測試

每個產品都在自己的資料夾中各自建置。Facade Framework 與 Facade Extension 的測試是隔離的：它們使用臨時的 Facade home 與編輯器設定檔，搭配假的 Agent CLI，因此絕不會動到你自己的 Agent、編輯器或 CLI 帳戶。手動試用建置結果時也請比照辦理：依 [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home) 所示使用臨時的 Facade home，並使用新的編輯器資料夾。

### Facade Framework

使用 [rustup](https://rustup.rs) 安裝 Rust。在 `framework/` 中，`rustup toolchain install` 會安裝 `rust-toolchain.toml` 所固定的版本。在 Windows 上，Rust 使用 MSVC 工具鏈建置。

```sh
cd framework
cargo build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # 在 Windows 上，於 PowerShell 中：scripts\test-all.ps1
```

`scripts/test-all.sh` 會在它專屬的臨時資料夾中執行所有測試；只要有測試失敗、寫入家目錄或遺留處理程序，它就會失敗。[Framework 測試](../../framework/quality/testing.md#commands)介紹了其他檢查，例如針對每個 commit 的建置檢查與壓力測試。

### Facade Extension

安裝 Node 24，也就是 `extension/.nvmrc` 指定的版本。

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

`npm run package` 會從 `extension/package.json` 中 `facadeFrameworkVersion` 所指定的發行版本取得 Facade Framework 的程式；若你的變更涉及 `framework/`，請設定 `FACADE_FRAMEWORK_PROGRAMS=source`，以便從中建置這些程式。整合測試套件會執行 `VSCODE_EXECUTABLE` 所指定的官方 VS Code，並使用它自己的設定檔與假的 CLI。在 Linux 與 Windows 上請設定這個變數；在 macOS 上，預設使用標準安裝的 VS Code。[Extension 測試](../../extension/quality/testing.md#commands)有詳細說明。

### Facade IDE

安裝 Node 24，也就是 `ide/.nvmrc` 指定的版本；安裝時會拒絕其他主要版本。

```sh
cd ide
npm install
cp node_modules/@vscode/codicons/dist/codicon.ttf src/vs/base/browser/ui/codicons/codicon/
npm run gulp compile-extensions
npm run transpile-client
./scripts/code.sh --user-data-dir=<new folder> --extensions-dir=<new folder>
```

安裝後需要執行一次 `cp` 與 `compile-extensions` 這兩個步驟：少了它們，每個圖示都會變成空白方框，內建擴充套件也無法啟用。提出 pull request 之前，請執行下列檢查，以及涵蓋你的變更的測試：

```sh
npm run valid-layers-check
npm run stylelint
npm run gulp -- hygiene
./scripts/test.sh --grep <pattern>
```

在 Windows 上，請使用帶相同參數的 `scripts\code.bat`，以及 `scripts\test.bat`。[IDE 工程](../../ide/engineering.md#working-on-it)逐一解說這些步驟，[IDE 發布](../../ide/release.md)說明如何建置安裝程式。

### 文件

在儲存庫根目錄下，以 Python 3.12 執行 `python3 -B ci/check_docs.py`，它會檢查文件中的每個相對連結是否都指向一個檔案，以及程式碼引用的每個規則 ID 是否都有定義。僅涉及文件的變更會執行這項檢查，而不執行程式碼的測試套件，除非它修改了程式碼會讀取的頁面：`docs/framework/spec/interfaces/` 中的 daemon 與 keeper API 頁面（由 Facade Framework 的協定測試檢查），或 `docs/process/ci-acceptance.md`（其內容必須與 `python3 -B ci/acceptance.py table` 的輸出相同）。在 Windows 上，請以 Python 3.12 的 `python` 取代 `python3`，並以 `python -X utf8 -B ci/acceptance.py table` 執行表格命令。

## 進行變更

### 開始之前

- **行為以規格為起點。** 要變更行為，請先開一個 issue 討論，或指出該變更所實作的規則。Facade Framework 與 Facade Extension 以編號規則規定各自的行為，例如 `NET-12` 或 `PICK-3`，分別見 [docs/framework/](../../framework/README.md) 與 [docs/extension/](../../extension/README.md)。Facade IDE 的功能規格見 [docs/ide/](../../ide/)。
- **已發布的介面與已儲存的資料，須先取得儲存庫擁有者的核准。** 這包括 daemon 與 keeper 協定、資料庫、ID，以及各產品儲存的檔案，如[相容性審查](../../framework/islands/engineering.md#compatibility-contracts)所述（ENG-8）。
- **README 檔案須先取得擁有者的核准**，你才能建立、編輯、刪除、翻譯、重新命名或移動其中任何一個，如 [README 核准](../../../AGENTS.md#readme-approval)規則所述。
- **相依套件的升級由擁有者發起。** 如果變更需要新的或不同的相依套件，要說明原因，並在同一個 commit 中附上對應的鎖定檔變更（DEV-6）。
- **保持簡單。** 審查時會依據擁有者的[產品原則](../../framework/islands/engineering.md#product-principles)：先把正常路徑做到出色；只為安全漏洞或正常路徑上的資料遺失增加複雜度；做出最簡單的版本，壓力測試失敗後才進行最佳化；不為沒人見過的問題撰寫程式碼，也不撰寫測試。

### 規格、程式碼與測試同步

- 先修改該行為所屬的規則，再修改引用它的頁面，最後修改程式碼。文件與程式碼在同一次變更中修改（ENG-10）。
- 在程式碼註解、測試名稱與 commit 訊息中，引用變更所實作或修改的規則 ID。已發布的 ID 永不重複使用。
- 單元測試隨其涵蓋的程式碼一起修改；修正已出現的 bug 時，要附上一個少了該修正就會失敗的測試（ENG-17、DEV-21）。在 Facade IDE 中，每個變更都附帶測試合入（[工程規則](../../ide/engineering.md#engineering-rules)）。測試失敗時，先單獨重新執行一次，再下結論（ENG-22）。
- Facade Extension 在同一次變更中翻譯所有供人閱讀的文字，而 Facade IDE 的語言套件遇到未翻譯的文字就會建置失敗；請參閱[在地化](#在地化)。

### 分支與歷史

從 `main` 建立分支，命名為 `feature/<number>-<name>`，編號取下一個沒有任何本機或遠端分支使用的數字。`main` 只接受經過審查的 `--no-ff` 合併，因此每個 pull request 都會以一個 merge commit 合入（[分支規範](../../ide/engineering.md#branch-discipline)）。至於分支本身的 commit 長什麼樣子，各產品有所不同。

在 Facade Framework 與 Facade Extension 中，分支是一條直線（[歷史](../../framework/islands/engineering.md#history)）：

- 分支由 `main` 加上它所修改的每個島各一個 commit 組成：沒有 merge commit，沒有未完成的 commit，合併時也不遺留 `fixup!`（ENG-2）。島（island）是程式碼中擁有自己介面的一部分，列在各產品的架構文件中（[Framework](../../framework/islands/architecture.md#islands)、[Extension](../../extension/islands/architecture.md#islands)）；對一個島的變更就是一個 commit。
- 在 `framework/` 中，每個 commit 都能建置成功，且 Cargo 會讓 `Cargo.lock` 保持原樣（ENG-3）。對於修改了 `framework/` 的 pull request，CI 會建置其中的每個 commit。
- 回應審查意見時，新增一個 `fixup! <title of the commit it fixes>` commit，並在合併前以 `git rebase --autosquash <base>` 壓縮這些 fixup。

在 Facade IDE 中，分支採用合併方式（[分支規範](../../ide/engineering.md#branch-discipline)）：

- 只合併，絕不 rebase，如此歷史才能顯示一個功能從哪裡開始、在哪裡結束。
- 讓 Facade IDE 自己的檔案集中在一起；在 VS Code 的檔案中加入可選的 hook，而不是改寫其邏輯，如此合併較新版 VS Code 的成本才能維持低廉。每個功能都有開關，關閉時就是原版 VS Code；工作區是例外，它就是產品本身。升級到較新的 VS Code 是一項獨立且需經審查的變更，絕不作為某個功能的一部分。

一個分支不得同時修改 `ide/` 與 `framework/` 或 `extension/`。請將這類變更拆成兩個分支：一個用於 `ide/`，一個用於其餘部分，讓兩者各自遵循自己的規則。

### Commit 訊息

Commit 訊息使用英文。對 Facade Framework 與 Facade Extension 而言，標題格式為 `<crate or module>: <what it does>`，例如 `daemon: …`、`panel: …`、`extension tests: …` 或 `docs/extension: …`。內文說明被修改的部分負責什麼、如何拆分、哪些行為改變了，並引用規則 ID。和程式碼及其註解一樣，訊息說明的是程式碼做什麼：不用流程用語，例如 island、freeze、spec 或 step，也不附規劃檔案的連結（ENG-4）。

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

這個範例只示範格式，並非真實的變更。

## Pull request

- 以 `main` 為目標提出 pull request，並寫明：
  - 變更了什麼、為什麼，以及它實作或修改的規則 ID；
  - 你執行了哪些檢查及其結果，以及哪些檢查你無法執行，例如在你沒有的作業系統上執行整合測試套件。
- CI 依 pull request 所修改的路徑執行：`Framework checks` 對應 `framework/`；`Extension checks` 對應 `extension/`、`framework/` 與 `docs/extension/`；`Extension Remote SSH` 對應 Facade Extension 與 Facade Framework 的程式碼；`CI acceptance shadow` 對應這兩個產品、它們的文件以及 `ci/`。Facade IDE 沒有針對 pull request 的工作流程，因此請自行執行它的檢查。請修正失敗的項目。
- 未經審查的內容不會進入 `main`。每個 pull request 都由擁有者合併，每次發布也都由擁有者進行。

## 在地化

- **Facade Extension** 以英文與十一種語言（`zh-cn`、`zh-tw`、`pt-br`、`es`、`ru`、`de`、`ja`、`fr`、`ko`、`tr` 與 `pl`）提供所有供人閱讀的文字，並與輸出這些文字的程式碼放在同一次變更中（DEV-18）。文字要透過 `vscode.l10n.t` 或資訊清單中的 `%key%` 輸出；然後執行 `node scripts/l10n.mjs export`，在 `extension/l10n/` 中翻譯新的文字，再執行 `node scripts/l10n.mjs check`（DEV-19）。Facade Framework、Facade Extension、CLI、YOLO 與各 CLI 的名稱不翻譯（DEV-20）。
- **Facade IDE** 透過內建語言套件支援同樣的十一種語言。Facade 的英文文字位於 `ide/locales/facade.i18n.en.json`，各語言的翻譯位於 `ide/locales/<folder>/facade.i18n.json`；在 `ide/` 中執行 `node build/lib/facade/checkTranslations.ts` 會檢查它們，如 [IDE 在地化](../../ide/localization.md)所述。
- **儲存庫文件：** [docs/locales/](../README.md) 存放 README、本指南與安全性政策的翻譯。這些翻譯依循英文檔案，兩者不一致時以英文檔案為準。

## 授權條款

提交貢獻即表示你同意你的貢獻依本專案的 [MIT 授權條款](../../../LICENSE.txt)授權。不需要簽署貢獻者授權協議，也不需要加上 sign-off。
