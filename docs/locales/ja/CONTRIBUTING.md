# Facade Code へのコントリビュート

> これは [CONTRIBUTING.md](../../../CONTRIBUTING.md) の翻訳です。両者が食い違う場合は、英語のファイルが優先されます。

ご協力ありがとうございます。Facade Code は VS Code のためのマルチエージェント オーケストレーターです。Claude Code や Codex などのエージェント CLI をあなたのコードの隣で実行し、ウィンドウやマシンを越えて連携させます。[github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) で、次の 3 つの製品としてオープンに開発されています。

| 製品 | 概要 | コード |
| --- | --- | --- |
| Facade Framework | お使いの複数のマシンにまたがってエージェント CLI を実行します。人とスクリプト向けに `facade` を、エージェントとアプリ向けに `facade-mcp` を備えています | `framework/`、Rust で記述 |
| Facade Extension | それらのエージェントを VS Code に取り込みます。エージェントのパネルと、各エージェントのターミナルです | `extension/`、TypeScript で記述 |
| Facade IDE | プロジェクト、worktree、エージェントチームのためのワークスペース バーを備えた VS Code のフォークで、プレビュー版です | `ide/`、TypeScript で記述 |

このガイドでは、バグの報告やアイデアの提案の方法、各製品のビルドとテストの方法、そして変更が `main` に入るまでの流れを説明します。セキュリティの脆弱性は、[SECURITY.md](SECURITY.md) に書かれているとおり非公開で報告してください。コーディングエージェントは [AGENTS.md](../../../AGENTS.md) にも従います。

## バグとアイデア

Issue はバグとアイデアのためのものです。Facade Code の仕組みを知るには、[README](README.md) と[ドキュメント](../../README.md)を読んでください。それらの誤りも、ほかのバグと同じくバグです。

まず[既存の Issue](https://github.com/y5ez3g/facadecode/issues) を検索し、そのうえで Bug report または Feature request のテンプレートを使って Issue を作成してください。Facade IDE では、Help > Report Issue（ヘルプ > 問題の報告）を使うと、バージョンが記入された状態で Issue が開きます。

バグの場合は、次のことを書いてください。

- 何をしたか、何を期待したか、実際には何が起きたか
- どの製品のどのバージョンか（確認方法は下の表のとおり）と、お使いの OS
- エージェントの問題であれば、どのエージェント CLI のどのバージョンか
- 問題を示すログの行（トークン、キー、その他の非公開の情報は取り除いたもの）。Facade Framework はログを Facade home 内の `framework/logs/` に保存します。Facade home は、`FACADE_HOME` で別のフォルダーを指定しない限り `~/.facade` です。

| 製品 | バージョンの確認方法 |
| --- | --- |
| Facade Framework | `facade --version` を実行すると `facade <build>` と表示されます。Facade IDE は同じ名前のコマンドをインストールします。PATH でそちらが先に見つかる場合は、代わりに IDE のリリースバージョンが、その横に VS Code のバージョンを添えて表示されます。 |
| Facade Extension | VS Code の Extensions（拡張機能）ビューに表示される Facade Code のバージョン |
| Facade IDE | Help > About（ヘルプ > バージョン情報） |

アイデアの場合は、考えている変更だけでなく、何を実現したいのかを書いてください。

Claude Code や Codex など、エージェント CLI そのものの問題は、その CLI の提供元が扱うものです。Facade Code が CLI を誤って起動した、誤って読み取った、または CLI に誤って入力した場合は、ここで報告してください。

## ビルドとテスト

各製品は、それぞれのフォルダーから単独でビルドします。Facade Framework と Facade Extension のテストは隔離されています。一時的な Facade home とエディターのプロファイル、そしてフェイクのエージェント CLI を使うため、あなた自身のエージェント、エディター、CLI のアカウントに触れることは決してありません。ビルドを手動で試すときも同じようにしてください。[framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home) に示されているとおり一時的な Facade home を使い、エディターには新しいフォルダーを使ってください。

### Facade Framework

[rustup](https://rustup.rs) で Rust をインストールします。`framework/` で `rustup toolchain install` を実行すると、`rust-toolchain.toml` で固定されているバージョンがインストールされます。Windows では、Rust は MSVC ツールチェーンでビルドします。

```sh
cd framework
cargo build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # Windows の PowerShell では: scripts\test-all.ps1
```

`scripts/test-all.sh` はすべてのテストを専用の一時フォルダーで実行し、テストが失敗したとき、ホームフォルダーに書き込んだとき、またはプロセスを残したときに失敗します。コミットごとのビルドチェックやストレステストなど、そのほかのチェックは [Framework のテスト](../../framework/quality/testing.md#commands)にあります。

### Facade Extension

`extension/.nvmrc` で指定されているバージョンである Node 24 をインストールします。

```sh
cd extension
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # Linux では: xvfb-run -a npm run test:integration
```

`npm run package` は、`extension/package.json` の `facadeFrameworkVersion` で指定されているリリースから Facade Framework のプログラムを取得します。変更が `framework/` に及ぶ場合は、`FACADE_FRAMEWORK_PROGRAMS=source` を設定して、プログラムをそこからビルドしてください。統合テストスイートは、`VSCODE_EXECUTABLE` で指定された公式の VS Code を、専用のプロファイルとフェイクの CLI で実行します。Linux と Windows ではこの変数を設定してください。macOS では標準のインストールが既定で使われます。詳細は [Extension のテスト](../../extension/quality/testing.md#commands)にあります。

### Facade IDE

`ide/.nvmrc` で指定されているバージョンである Node 24 をインストールします。ほかのメジャーバージョンでは、インストールが拒否されます。

```sh
cd ide
npm install
cp node_modules/@vscode/codicons/dist/codicon.ttf src/vs/base/browser/ui/codicons/codicon/
npm run gulp compile-extensions
npm run transpile-client
./scripts/code.sh --user-data-dir=<new folder> --extensions-dir=<new folder>
```

`cp` と `compile-extensions` の手順は、インストール後に一度だけ必要です。これらを行わないと、すべてのアイコンが空の四角になり、組み込みの拡張機能がアクティブ化に失敗します。プルリクエストの前に、チェックと、変更をカバーするテストを実行してください。

```sh
npm run valid-layers-check
npm run stylelint
npm run gulp -- hygiene
./scripts/test.sh --grep <pattern>
```

Windows では、同じフラグを付けた `scripts\code.bat` と、`scripts\test.bat` を使ってください。各手順は [IDE のエンジニアリング](../../ide/engineering.md#working-on-it)で説明されており、インストーラーは [IDE のリリース](../../ide/release.md)に従ってビルドします。

### ドキュメント

リポジトリのルートで Python 3.12 を使って `python3 -B ci/check_docs.py` を実行すると、ドキュメント内のすべての相対リンクがファイルにつながっていること、そしてコードが引用するすべてのルール ID が定義されていることをチェックします。ドキュメントだけの変更では、コードのテストスイートではなくこのチェックを実行します。ただし、コードが読み込むページを変更する場合は別です。該当するのは、Facade Framework のプロトコルテストがチェックする `docs/framework/spec/interfaces/` 内のデーモンとキーパーの API ページと、`python3 -B ci/acceptance.py table` の出力と一致しなければならない `docs/process/ci-acceptance.md` です。Windows では、`python3` の代わりに Python 3.12 の `python` を実行し、表は `python -X utf8 -B ci/acceptance.py table` として実行します。

## 変更を加える

### 始める前に

- **動作は仕様から始まります**。動作の変更は、まず Issue を作成して相談するか、その変更が実装するルールを示してください。Facade Framework と Facade Extension は、`NET-12` や `PICK-3` のような番号付きのルールとして、動作を [docs/framework/](../../framework/README.md) と [docs/extension/](../../extension/README.md) に規定しています。Facade IDE の機能は [docs/ide/](../../ide/) に規定されています。
- **公開インターフェースと保存データの変更には、事前にリポジトリのオーナーの承認が必要です**。[互換性レビュー](../../framework/islands/engineering.md#compatibility-contracts)にあるとおり、これにはデーモンとキーパーのプロトコル、データベース、ID、各製品が保存するファイルが含まれます（ENG-8）。
- **README ファイルには、事前にオーナーの承認が必要です**。[README の承認](../../../AGENTS.md#readme-approval)ルールにあるとおり、作成、編集、削除、翻訳、名前の変更、移動のいずれも、承認を得てから行ってください。
- **依存関係のアップグレードはオーナーが始めます**。新しい依存関係や別の依存関係を必要とする変更では、その理由を述べ、ロックファイルの変更を同じコミットに含めます（DEV-6）。
- **シンプルに保ってください**。レビューでは、オーナーの[製品の原則](../../framework/islands/engineering.md#product-principles)を適用します：まず正常系を優れたものにする。複雑さを加えるのは、セキュリティホールか、正常系でのデータ消失に対処するときだけにする。最もシンプルなバージョンを作り、最適化はストレステストが失敗してから行う。誰も遭遇していない問題のためのコードもテストも書かない。

### 仕様、コード、テストを一緒に

- まずその動作を定めるルールを変更し、次にそのルールを引用しているページ、最後にコードを変更します。ドキュメントは、コードと同じ変更の中で変更します（ENG-10）。
- 変更が実装または変更するルールの ID を、コードコメント、テスト名、コミットメッセージで引用します。リリース済みの ID は決して再利用しません。
- ユニットテストは、それがカバーするコードと一緒に変更します。実際に現れたバグの修正には、その修正がなければ失敗するテストを添えます（ENG-17、DEV-21）。Facade IDE では、すべての変更がテストとともに取り込まれます（[エンジニアリングのルール](../../ide/engineering.md#engineering-rules)）。結論を出す前に、失敗したテストを単独でもう一度実行してください（ENG-22）。
- Facade Extension は人が読むすべてのテキストを同じ変更の中で翻訳し、Facade IDE の言語パックは未翻訳のテキストがあるとビルドに失敗します。[ローカライズ](#ローカライズ)を参照してください。

### ブランチと履歴

`main` から `feature/<number>-<name>` という名前でブランチを作成し、番号にはローカルとリモートのどのブランチもまだ使っていない次の番号を使います。`main` はレビュー後の `--no-ff` マージだけを受け入れるため、すべてのプルリクエストはマージコミットとして取り込まれます（[ブランチの規律](../../ide/engineering.md#branch-discipline)）。ブランチ自体のコミットがどのような形になるかは、製品によって異なります。

Facade Framework と Facade Extension では、ブランチは一直線です（[履歴](../../framework/islands/engineering.md#history)）。

- ブランチは、`main` の後に、変更するアイランドごとに 1 つのコミットが続く形にします。マージコミットも作業途中のコミットも含めず、マージする時点で `fixup!` を残しません（ENG-2）。アイランド（island）とは独自のインターフェースを持つコードの一部で、各製品のアーキテクチャ（[Framework](../../framework/islands/architecture.md#islands)、[Extension](../../extension/islands/architecture.md#islands)）に一覧があります。1 つのアイランドへの変更は 1 つのコミットです。
- `framework/` では、どのコミットもビルドでき、Cargo は `Cargo.lock` を変更しません（ENG-3）。CI は、`framework/` を変更するプルリクエストの各コミットをビルドします。
- レビューに対応するには `fixup! <title of the commit it fixes>` コミットを追加し、マージの前に `git rebase --autosquash <base>` で fixup をスカッシュします。

Facade IDE では、ブランチはマージを使います（[ブランチの規律](../../ide/engineering.md#branch-discipline)）。

- リベースは決してせず、マージします。そうすることで、機能がどこで始まりどこで終わったかが履歴からわかります。
- Facade IDE のファイルは一か所にまとめ、VS Code のファイルではロジックを書き換えずにオプションのフックを追加します。そうすることで、新しい VS Code をマージするコストを低く保てます。どの機能にもスイッチがあり、オフにすると素の VS Code になります。ただし、製品そのものであるワークスペースは例外です。新しい VS Code への移行は、それ自体がレビューを受ける独立した変更であり、決して機能の一部にはしません。

1 つのブランチで、`ide/` を `framework/` や `extension/` と一緒に変更してはいけません。そのような変更は `ide/` 用のブランチとそれ以外用のブランチに分け、それぞれが自身のルールに従うようにします。

### コミットメッセージ

コミットメッセージは英語で書きます。Facade Framework と Facade Extension では、タイトルを `<crate or module>: <what it does>` の形にします。たとえば `daemon: …`、`panel: …`、`extension tests: …`、`docs/extension: …` のようにします。本文には、変更した部分が何を所有しているか、どう分割されているか、どの動作が変わったかを書き、ルール ID を引用します。コードやそのコメントと同じく、メッセージにはコードが何をするかを書きます。island、freeze、spec、step のようなプロセスの用語は使わず、計画ファイルへのリンクも含めません（ENG-4）。

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

この例は形式を示すためだけのもので、実際の変更ではありません。

## プルリクエスト

- プルリクエストは `main` に対して作成し、次のことを書いてください。
  - 何をなぜ変更するのか、そしてそれが実装または変更するルールの ID
  - 実行したチェックとその結果、および実行できなかったチェック（たとえば、手元にない OS での統合テストスイート）
- CI は、プルリクエストが変更するパスに応じて実行されます。`framework/` には `Framework checks`、`extension/`・`framework/`・`docs/extension/` には `Extension checks`、Facade Extension と Facade Framework のコードには `Extension Remote SSH`、両製品とそのドキュメントおよび `ci/` には `CI acceptance shadow` が実行されます。Facade IDE にはプルリクエスト用のワークフローがないため、そのチェックは自分で実行してください。失敗したものは修正してください。
- レビューを経ずに `main` に入るものはありません。すべてのプルリクエストのマージと、すべてのリリースは、オーナーが行います。

## ローカライズ

- **Facade Extension** は、人が読むすべてのテキストを、英語と 11 の言語（`zh-cn`、`zh-tw`、`pt-br`、`es`、`ru`、`de`、`ja`、`fr`、`ko`、`tr`、`pl`）で、そのテキストを表示するコードと同じ変更の中で提供します（DEV-18）。テキストは `vscode.l10n.t` またはマニフェストの `%key%` を通して表示し、`node scripts/l10n.mjs export` を実行してから `extension/l10n/` で新しいテキストを翻訳し、`node scripts/l10n.mjs check` を実行します（DEV-19）。Facade Framework、Facade Extension、CLI、YOLO、および各 CLI の名前は翻訳しません（DEV-20）。
- **Facade IDE** は、組み込みの言語パックを通じて同じ 11 の言語に対応しています。Facade の英語のテキストは `ide/locales/facade.i18n.en.json` に、各言語の翻訳は `ide/locales/<folder>/facade.i18n.json` にあります。[IDE のローカライズ](../../ide/localization.md)にあるとおり、`ide/` で実行する `node build/lib/facade/checkTranslations.ts` がそれらをチェックします。
- **リポジトリのドキュメント：** [docs/locales/](../README.md) には、README、このガイド、セキュリティポリシーの翻訳があります。翻訳は英語のファイルに従い、両者が食い違う場合は英語のファイルが優先されます。

## ライセンス

コントリビュートすることにより、あなたは自分のコントリビューションがプロジェクトの [MIT ライセンス](../../../LICENSE.txt)の下でライセンスされることに同意します。署名すべきコントリビューターライセンス契約はなく、追加すべきサインオフもありません。
