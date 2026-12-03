<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**VS Code のためのマルチエージェント オーケストレーター。**

同じ IDE ウィンドウで、各エージェントの CLI の実行、コードの編集、変更の確認ができます。自身のアカウントやサブスクリプションを使用し、ウィンドウやマシンを越えてエージェント同士を連携させましょう。

[![ウェブサイト: facadecode.com](https://img.shields.io/badge/%E3%82%A6%E3%82%A7%E3%83%96%E3%82%B5%E3%82%A4%E3%83%88-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: インストール](https://img.shields.io/badge/VS%20Code%20Marketplace-%E3%82%A4%E3%83%B3%E3%82%B9%E3%83%88%E3%83%BC%E3%83%AB-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: インストール](https://img.shields.io/badge/Open%20VSX-%E3%82%A4%E3%83%B3%E3%82%B9%E3%83%88%E3%83%BC%E3%83%AB-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: IDE をダウンロード](https://img.shields.io/badge/Releases-IDE%20%E3%82%92%E3%83%80%E3%82%A6%E3%83%B3%E3%83%AD%E3%83%BC%E3%83%89-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: バグを報告](https://img.shields.io/badge/Issues-%E3%83%90%E3%82%B0%E3%82%92%E5%A0%B1%E5%91%8A-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · **日本語** · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![facadecode.com で 2 分間のデモを見る](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## インストール

```sh
code --install-extension facade.facadecode
```

[VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) または [Open VSX](https://open-vsx.org/extension/facade/facadecode) から **Facade Code** をインストールすることもできます。デスクトップ版の VS Code を使用してください。macOS、Linux、Windows 向けに、それぞれ x64 版と arm64 版のパッケージを用意しています。

拡張機能には Facade Framework が含まれています。エージェントを実行するマシンに、使用する CLI をインストールし、必要に応じてサインインしてください。[対応する CLI の種類](../../../extension/README.md#supported-agent-clis) を参照してください。

> **CLI が対応している場合、エージェントは既定で確認プロンプトなしに実行されます。** 実行先マシンで `yolo` をオフにすると、CLI 本来の確認プロンプトとサンドボックスが適用されます。設定は起動や再開のたびに読み込まれます。[拡張機能のインストール手順](../../../extension/README.md#install) を参照してください。

## Agent Panel

**同じウィンドウでコードを編集し、エージェントを操作できます。**

Facade Code は、ファイルを開くのと同じエディター領域のターミナルタブでエージェントの CLI を実行します。ツールやアカウントは CLI 本来のものを使います。パネルには、Facade Code が管理する実行中のエージェントのうち、現在のフィルターに一致するものが表示されます。

- **カードからターミナルを開く。** タブを閉じてもエージェントは動き続けます。Pin したタブを閉じると、そのワークスペースの Pin も解除されます。カードを選ぶとターミナルを開き直せます。
- **各エージェントの状態を確認する。** カードにはエージェントの状態や、対応が必要な項目、エラー、直近の入力などが表示されます。詳細では、セッション名またはターミナルのタイトル、エージェント参照、開始時刻、作業場所を確認できます。ウィンドウを再読み込みしてもエージェントは動き続けます。
- **フォルダーや作業ツリーを選ぶ。** 選んだフォルダーでエージェントを実行できます。変更を分けて作業する場合は Git の作業ツリーを作成できます。エージェントを **Pin** しておくと、ワークスペースを開き直したときにターミナルを再表示したり、セッションの復元を試みたりできます。保存済みセッションのない Pin では、現在の CLI エントリを使って新しいエージェントを起動することがあります。保存済みのセッションを再開するには **Resume Agent...** を選びます。[Pin と Resume の動作](../../../extension/GUIDE.md#resume-and-pin) を参照してください。

## Agent Use

**エージェントにタスクを任せ、連携させる。**

対応する CLI が Facade の MCP ツールに接続すると、エージェントは新しいエージェントを起動できます。アクセスできるエージェントに対しては、検索、停止、メッセージの送受信、ターミナル画面の読み取り、テキスト入力やキー操作も行えます。

- **エージェントを起動する。** 別のエージェントで使う設定済み CLI、接続可能なマシン、フォルダーまたは新しい作業ツリーを選び、最初のタスクを渡すように依頼できます。
- **メッセージを送る。** Facade Code はメッセージをまとめて貼り付けます。未送信の入力や応答待ちのプロンプトがあれば、入力欄が空くまで待ちます。送信できなかった場合は失敗を報告します。ターミナルの `facade send` からメッセージを送り、そのメッセージへの返信を待つこともできます。
- **待機中のエージェントを手助けする。** ターミナルの内容を確認し、回答を入力できます。子エージェントが認識できる種類の入力を 30 秒待つか、エラー状態が 30 秒続くと、Facade Code は起動元のエージェントに通知します。

## Agent Mesh

**複数のウィンドウやマシンでエージェントを連携させる。**

同じ Facade ホームを使うウィンドウは、同じ Framework のエージェント記録を参照します。別のマシンのエージェントと連携するには、**マシンの管理...** で接続します。

- **ウィンドウ間で連携する。** 既定の **自動** フィルターには、現在のワークスペースに関連するエージェントが表示されます。**すべて** には、接続可能なマシンで Facade Code が管理している実行中のエージェントが表示されます。`yolo` がオンなら、エージェントは Framework がアクセスできるエージェントを操作できます。オフなら、自分と同じ起動ツリーに属するエージェントに限られます。
- **リモートのワークスペースを使う。** [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh) ウィンドウでは、ワークスペース拡張機能が SSH ホスト上で動作し、そのホストのファイル、ツール、アカウントを使います。別のマシンを利用するには、ワークスペースのホストから Facade で接続します。接続先では Facade Framework と使用する CLI があれば、VS Code をインストールせずに実行できます。[マシンへの接続手順](../../../extension/GUIDE.md#machines-and-remote-windows) を参照してください。
- **スマートフォンから調整。** [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control) を使用して、スマートフォンの Claude アプリをコンピューター上の Claude Code セッションに接続します。そのセッションが Facade Code を通じて他のエージェントを調整し、進行状況をスマートフォンに報告します。

<sub>Remote Control には、サポートされているバージョンの Claude Code、対象のサブスクリプション、およびフルスコープでのサインインが必要です。[セットアップ要件](https://code.claude.com/docs/en/remote-control#requirements) を参照してください。</sub>

## Facade Code IDE (Preview)

**複数のプロジェクト。ひとつのウィンドウ。**

専用のワークスペースバーでプロジェクト、機能開発用の作業ツリー、エージェントチームを整理します。プロジェクトを切り替えると、対応するファイルやターミナルも切り替わります。エージェントはバックグラウンドで動き続けます。

IDE プレビュー版のダウンロード：[macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [すべてのリリース](https://github.com/y5ez3g/facadecode/releases)

この IDE は VS Code のフォークであり、既存のエディターと共存してインストールされ、設定、拡張機能、`facade` コマンドなど何も共有しません。拡張機能は [Open VSX](https://open-vsx.org) から提供されます。Microsoft 独自のいくつかの拡張機能（Remote Development や C/C++ など）は公式の Microsoft ビルドでのみ動作します。アーキテクチャと仕様は [`docs/ide/`](../../ide/) にあります。

## ソースからのビルド

- **拡張機能：**コーディングエージェントに [`extension/AGENTS.md`](../../../extension/AGENTS.md) を渡してパッケージをビルドします。
- **IDE：**コーディングエージェントに [`docs/ide/RELEASE.md`](../../ide/release.md) を渡してアプリケーションをビルドします。

コントリビューションガイドラインとブランチのルールについては、[`CONTRIBUTING.md`](CONTRIBUTING.md) および [`docs/ide/ENGINEERING.md`](../../ide/engineering.md) を参照してください。

## フィードバック

- **バグ報告とアイデア：**[GitHub Issues](https://github.com/y5ez3g/facadecode/issues)、または IDE の **Help > Report Issue（ヘルプ > 問題の報告）**。
- **セキュリティの脆弱性：**[`SECURITY.md`](SECURITY.md) に従って非公開で報告してください。

## ライセンス

MIT ライセンスです。[`LICENSE.txt`](../../../LICENSE.txt) を参照してください。IDE は VS Code のフォークであり、VS Code の MIT 表記は [`ide/LICENSE.txt`](../../../ide/LICENSE.txt) に残されています。

<sub>Facade Code は独立した製品であり、表示されているサードパーティツールの提供元と提携、推奨、または後援の関係にはありません。すべてのサードパーティの商標およびロゴは、それぞれの所有者に帰属します。</sub>
