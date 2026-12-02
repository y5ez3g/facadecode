# Facade Code에 기여하기

> 이 문서는 [CONTRIBUTING.md](../../../CONTRIBUTING.md)의 번역입니다. 두 파일의 내용이 다르면 영어 파일이 우선합니다.

도와주셔서 고맙습니다. Facade Code는 VS Code를 위한 멀티 에이전트 오케스트레이터입니다. Claude Code, Codex 같은 에이전트 CLI를 코드 옆에서 실행하고, 창과 머신을 넘어 서로 협업하게 합니다. Facade Code는 [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode)에서 다음 세 제품으로 공개 개발됩니다.

| 제품 | 설명 | 코드 |
| --- | --- | --- |
| Facade Framework | 본인의 여러 머신에서 에이전트 CLI를 실행합니다. 사람과 스크립트용 `facade`, 에이전트와 앱용 `facade-mcp`를 제공합니다 | `framework/`, Rust로 작성 |
| Facade Extension | 이 에이전트들을 VS Code로 가져옵니다. 에이전트 패널과 각 에이전트의 터미널을 제공합니다 | `extension/`, TypeScript로 작성 |
| Facade IDE | 프로젝트, worktree, 에이전트 팀을 위한 워크스페이스 바를 갖춘 VS Code 포크로, 미리 보기 단계입니다 | `ide/`, TypeScript로 작성 |

이 가이드는 버그를 신고하거나 아이디어를 제안하는 방법, 각 제품을 빌드하고 테스트하는 방법, 그리고 변경 사항이 `main`에 들어가는 과정을 설명합니다. 보안 취약점은 [SECURITY.md](SECURITY.md)에 안내된 대로 비공개로 신고해 주세요. 코딩 에이전트는 [AGENTS.md](../../../AGENTS.md)도 따릅니다.

## 버그와 아이디어

이슈는 버그와 아이디어를 위한 곳입니다. Facade Code의 작동 방식을 알아보려면 [README](README.md)와 [문서](../../README.md)를 읽어 보세요. 이 문서들의 오류도 다른 버그와 마찬가지로 버그입니다.

먼저 [기존 이슈](https://github.com/y5ez3g/facadecode/issues)를 검색한 다음, Bug report 또는 Feature request 템플릿으로 이슈를 여세요. Facade IDE에서는 Help > Report Issue(도움말 > 문제 보고)를 사용하면 버전이 채워진 이슈가 열립니다.

버그라면 다음을 적어 주세요.

- 무엇을 했는지, 무엇을 기대했는지, 실제로는 무슨 일이 일어났는지
- 어떤 제품의 어떤 버전인지(확인 방법은 아래 표 참고), 그리고 운영 체제
- 에이전트 문제라면 어떤 에이전트 CLI의 어떤 버전인지
- 문제를 보여 주는 로그 줄(토큰, 키, 기타 비공개 정보는 제거한 것). Facade Framework는 Facade home 안의 `framework/logs/`에 로그를 보관합니다. Facade home은 `FACADE_HOME`이 다른 폴더를 지정하지 않는 한 `~/.facade`입니다.

| 제품 | 버전 확인 방법 |
| --- | --- |
| Facade Framework | `facade --version`을 실행하면 `facade <build>`가 출력됩니다. Facade IDE는 같은 이름의 명령을 설치하며, PATH에서 그 명령이 먼저 오는 경우에는 대신 IDE의 릴리스 버전이 그 옆의 VS Code 버전과 함께 표시됩니다. |
| Facade Extension | VS Code의 Extensions(확장) 보기에 표시되는 Facade Code 버전 |
| Facade IDE | Help > About(도움말 > 정보) |

아이디어라면 염두에 둔 변경 사항만이 아니라 무엇을 이루고 싶은지를 적어 주세요.

Claude Code나 Codex 같은 에이전트 CLI 자체의 문제는 해당 CLI 제공업체가 다룰 문제입니다. Facade Code가 CLI를 잘못 시작하거나, 잘못 읽거나, CLI에 잘못 입력할 때는 여기에 신고해 주세요.

## 빌드와 테스트

각 제품은 자기 폴더에서 독립적으로 빌드됩니다. Facade Framework와 Facade Extension의 테스트는 격리되어 있습니다. 임시 Facade home과 편집기 프로필, 가짜 에이전트 CLI를 사용하므로 본인의 에이전트, 편집기, CLI 계정을 절대 건드리지 않습니다. 직접 빌드를 시험해 볼 때도 똑같이 하세요. [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home)에 나온 대로 임시 Facade home을 사용하고, 편집기에는 새 폴더를 사용하세요.

### Facade Framework

[rustup](https://rustup.rs)으로 Rust를 설치합니다. `framework/`에서 `rustup toolchain install`을 실행하면 `rust-toolchain.toml`에 고정된 버전이 설치됩니다. Windows에서 Rust는 MSVC 툴체인으로 빌드합니다.

```sh
cd framework
cargo build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # Windows의 PowerShell에서: scripts\test-all.ps1
```

`scripts/test-all.sh`는 모든 테스트를 자체 임시 폴더에서 실행하며, 테스트가 실패하거나 홈 폴더에 쓰거나 프로세스를 남기면 실패합니다. 커밋별 빌드 검사와 스트레스 테스트 같은 다른 검사는 [Framework 테스트](../../framework/quality/testing.md#commands)에 있습니다.

### Facade Extension

`extension/.nvmrc`에 지정된 버전인 Node 24를 설치합니다.

```sh
cd extension
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # Linux에서: xvfb-run -a npm run test:integration
```

`npm run package`는 `extension/package.json`의 `facadeFrameworkVersion`이 지정하는 릴리스에서 Facade Framework의 프로그램을 가져옵니다. 변경 사항이 `framework/`를 건드리면 `FACADE_FRAMEWORK_PROGRAMS=source`를 설정해 프로그램을 거기서 빌드하세요. 통합 테스트 스위트는 `VSCODE_EXECUTABLE`이 지정하는 공식 VS Code를 자체 프로필과 가짜 CLI로 실행합니다. Linux와 Windows에서는 이 변수를 설정하세요. macOS에서는 표준 설치가 기본값입니다. 자세한 내용은 [Extension 테스트](../../extension/quality/testing.md#commands)에 있습니다.

### Facade IDE

`ide/.nvmrc`에 지정된 버전인 Node 24를 설치합니다. 다른 메이저 버전으로는 설치가 거부됩니다.

```sh
cd ide
npm install
cp node_modules/@vscode/codicons/dist/codicon.ttf src/vs/base/browser/ui/codicons/codicon/
npm run gulp compile-extensions
npm run transpile-client
./scripts/code.sh --user-data-dir=<new folder> --extensions-dir=<new folder>
```

`cp`와 `compile-extensions` 단계는 설치 후 한 번만 필요합니다. 이 단계를 거치지 않으면 모든 아이콘이 빈 상자로 표시되고 기본 제공 확장이 활성화에 실패합니다. 풀 리퀘스트 전에 검사와 변경 사항을 다루는 테스트를 실행하세요.

```sh
npm run valid-layers-check
npm run stylelint
npm run gulp -- hygiene
./scripts/test.sh --grep <pattern>
```

Windows에서는 같은 플래그를 붙인 `scripts\code.bat`과 `scripts\test.bat`을 사용하세요. 각 단계는 [IDE 엔지니어링](../../ide/engineering.md#working-on-it)에서 설명하며, 설치 프로그램은 [IDE 릴리스](../../ide/release.md)에 따라 빌드합니다.

### 문서

저장소 루트에서 Python 3.12로 `python3 -B ci/check_docs.py`를 실행하면, 문서의 모든 상대 링크가 파일로 이어지는지와 코드가 인용하는 모든 규칙 ID가 정의되어 있는지를 검사합니다. 문서만 바꾸는 변경은 코드 테스트 스위트가 아니라 이 검사를 실행합니다. 단, 코드가 읽는 페이지를 바꾸는 경우는 예외입니다. 해당 페이지는 Facade Framework의 프로토콜 테스트가 검사하는 `docs/framework/spec/interfaces/`의 데몬 및 키퍼 API 페이지와, `python3 -B ci/acceptance.py table`의 출력과 같아야 하는 `docs/process/ci-acceptance.md`입니다. Windows에서는 `python3` 대신 Python 3.12의 `python`을 실행하고, 표는 `python -X utf8 -B ci/acceptance.py table`로 실행하세요.

## 변경하기

### 시작하기 전에

- **동작은 사양에서 시작합니다.** 동작을 바꾸려면 먼저 이슈를 열어 논의하거나, 그 변경이 구현하는 규칙을 알려 주세요. Facade Framework와 Facade Extension은 `NET-12`나 `PICK-3` 같은 번호가 붙은 규칙으로 동작을 [docs/framework/](../../framework/README.md)와 [docs/extension/](../../extension/README.md)에 명시합니다. Facade IDE의 기능은 [docs/ide/](../../ide/)에 명시되어 있습니다.
- **공개된 인터페이스와 저장 데이터를 바꾸려면 먼저 저장소 소유자의 승인이 필요합니다.** 여기에는 [호환성 검토](../../framework/islands/engineering.md#compatibility-contracts)에 나온 대로 데몬 및 키퍼 프로토콜, 데이터베이스, ID, 그리고 제품이 저장하는 파일이 포함됩니다(ENG-8).
- **README 파일은 먼저 소유자의 승인이 필요합니다.** [README 승인](../../../AGENTS.md#readme-approval) 규칙에 따라, README 파일을 만들거나 편집, 삭제, 번역, 이름 변경, 이동하기 전에 승인을 받아야 합니다.
- **의존성 업그레이드는 소유자가 시작합니다.** 새 의존성이나 다른 의존성이 필요한 변경은 그 이유를 밝히고, lock 파일 변경을 같은 커밋에 포함합니다(DEV-6).
- **단순하게 유지하세요.** 리뷰에서는 소유자의 [제품 원칙](../../framework/islands/engineering.md#product-principles)을 적용합니다. 먼저 정상 경로를 훌륭하게 만듭니다. 복잡성은 보안 허점이나 정상 경로에서의 데이터 손실에 대해서만 추가합니다. 가장 단순한 버전을 만들고, 최적화는 스트레스 테스트가 실패한 뒤에만 합니다. 아무도 본 적 없는 문제를 위한 코드도 테스트도 작성하지 않습니다.

### 사양, 코드, 테스트를 함께

- 그 동작을 정의하는 규칙을 먼저 바꾸고, 그다음 그 규칙을 인용하는 페이지를, 마지막으로 코드를 바꿉니다. 문서는 코드와 같은 변경 안에서 바뀝니다(ENG-10).
- 변경이 구현하거나 바꾸는 규칙의 ID를 코드 주석, 테스트 이름, 커밋 메시지에 인용합니다. 릴리스된 ID는 절대 재사용하지 않습니다.
- 단위 테스트는 그 테스트가 다루는 코드와 함께 바뀌며, 실제로 나타난 버그의 수정에는 그 수정이 없으면 실패하는 테스트가 함께 들어갑니다(ENG-17, DEV-21). Facade IDE에서는 모든 변경이 테스트와 함께 들어갑니다([엔지니어링 규칙](../../ide/engineering.md#engineering-rules)). 결론을 내리기 전에 실패한 테스트를 단독으로 다시 실행하세요(ENG-22).
- Facade Extension은 사람이 읽는 모든 텍스트를 같은 변경 안에서 번역하며, Facade IDE의 언어 팩은 번역되지 않은 텍스트가 있으면 빌드에 실패합니다. [현지화](#현지화)를 참고하세요.

### 브랜치와 히스토리

`main`에서 `feature/<number>-<name>` 형식으로 브랜치를 만들고, 번호는 로컬이나 원격의 어떤 브랜치도 쓰지 않은 다음 번호를 사용합니다. `main`은 리뷰를 거친 `--no-ff` 병합만 받으므로, 모든 풀 리퀘스트는 병합 커밋으로 들어갑니다([브랜치 규율](../../ide/engineering.md#branch-discipline)). 브랜치 자체의 커밋이 어떤 모습인지는 제품마다 다릅니다.

Facade Framework와 Facade Extension에서 브랜치는 일직선입니다([히스토리](../../framework/islands/engineering.md#history)).

- 브랜치는 `main` 뒤에 변경하는 아일랜드마다 커밋이 하나씩 이어지는 형태입니다. 병합 커밋이나 작업 중인 커밋이 없어야 하고, 병합할 때 `fixup!`이 남아 있으면 안 됩니다(ENG-2). 아일랜드(island)는 자체 인터페이스를 가진 코드의 한 부분으로, 각 제품의 아키텍처([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands))에 나열되어 있습니다. 아일랜드 하나에 대한 변경은 커밋 하나입니다.
- `framework/`에서는 모든 커밋이 빌드되며, Cargo는 `Cargo.lock`을 그대로 둡니다(ENG-3). CI는 `framework/`를 바꾸는 풀 리퀘스트의 각 커밋을 빌드합니다.
- 리뷰에 대응하려면 `fixup! <title of the commit it fixes>` 커밋을 추가하고, 병합 전에 `git rebase --autosquash <base>`로 fixup 커밋들을 스쿼시합니다.

Facade IDE에서는 브랜치를 병합합니다([브랜치 규율](../../ide/engineering.md#branch-discipline)).

- 병합하고, 절대 리베이스하지 마세요. 그래야 기능이 어디서 시작해 어디서 끝났는지 히스토리에 드러납니다.
- Facade IDE의 파일은 한곳에 모으고, VS Code의 파일에는 로직을 다시 쓰는 대신 선택적인 훅을 추가하세요. 그래야 새 VS Code를 병합하는 비용이 낮게 유지됩니다. 모든 기능에는 스위치가 있으며, 끄면 순정 VS Code가 됩니다. 단, 제품 그 자체인 워크스페이스는 예외입니다. 새 VS Code로 옮기는 작업은 별도로 리뷰를 거치는 독립된 변경이며, 절대 기능의 일부가 아닙니다.

한 브랜치에서 `ide/`를 `framework/`나 `extension/`과 함께 바꾸면 안 됩니다. 그런 변경은 `ide/`용 브랜치와 나머지를 위한 브랜치로 나누어, 각각이 자기 규칙을 따르게 하세요.

### 커밋 메시지

커밋 메시지는 영어로 씁니다. Facade Framework와 Facade Extension에서 제목은 `<crate or module>: <what it does>` 형식이며, 예를 들면 `daemon: …`, `panel: …`, `extension tests: …`, `docs/extension: …` 같은 형태입니다. 본문에는 변경된 부분이 무엇을 소유하는지, 어떻게 나뉘는지, 어떤 동작이 바뀌었는지를 쓰고, 규칙 ID를 인용합니다. 코드와 그 주석처럼 메시지도 코드가 무엇을 하는지를 말합니다. island, freeze, spec, step 같은 프로세스 용어를 쓰지 않고, 계획 파일로 가는 링크도 넣지 않습니다(ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

이 예시는 형식만 보여 주며, 실제 변경이 아닙니다.

## 풀 리퀘스트

- 풀 리퀘스트는 `main`을 대상으로 열고, 다음을 적어 주세요.
  - 무엇을 왜 바꾸는지, 그리고 그 변경이 구현하거나 바꾸는 규칙의 ID
  - 실행한 검사와 그 결과, 그리고 실행하지 못한 검사(예: 갖고 있지 않은 운영 체제에서의 통합 테스트 스위트)
- CI는 풀 리퀘스트가 바꾸는 경로에 따라 실행됩니다. `framework/`에는 `Framework checks`가, `extension/`, `framework/`, `docs/extension/`에는 `Extension checks`가, Facade Extension과 Facade Framework의 코드에는 `Extension Remote SSH`가, 두 제품과 그 문서, 그리고 `ci/`에는 `CI acceptance shadow`가 실행됩니다. Facade IDE에는 풀 리퀘스트 워크플로가 없으므로 검사를 직접 실행하세요. 실패한 것은 고치세요.
- 리뷰 없이 `main`에 들어가는 것은 없습니다. 모든 풀 리퀘스트의 병합과 모든 릴리스는 소유자가 합니다.

## 현지화

- **Facade Extension**은 사람이 읽는 모든 텍스트를 영어와 11개 언어(`zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr`, `pl`)로, 그 텍스트를 표시하는 코드와 같은 변경 안에서 제공합니다(DEV-18). 텍스트는 `vscode.l10n.t`나 매니페스트의 `%key%`를 통해 표시하고, `node scripts/l10n.mjs export`를 실행한 다음 `extension/l10n/`에서 새 텍스트를 번역하고, `node scripts/l10n.mjs check`를 실행하세요(DEV-19). Facade Framework, Facade Extension, CLI, YOLO와 각 CLI의 이름은 번역하지 않습니다(DEV-20).
- **Facade IDE**는 기본 제공 언어 팩을 통해 같은 11개 언어를 지원합니다. Facade의 영어 텍스트는 `ide/locales/facade.i18n.en.json`에, 각 언어의 번역은 `ide/locales/<folder>/facade.i18n.json`에 있습니다. [IDE 현지화](../../ide/localization.md)에 나온 대로, `ide/`에서 실행하는 `node build/lib/facade/checkTranslations.ts`가 이를 검사합니다.
- **저장소 문서:** [docs/locales/](../README.md)에는 README, 이 가이드, 보안 정책의 번역이 있습니다. 번역은 영어 파일을 따르며, 둘이 다르면 영어 파일이 우선합니다.

## 라이선스

기여함으로써 본인의 기여가 프로젝트의 [MIT 라이선스](../../../LICENSE.txt)에 따라 라이선스되는 데 동의하게 됩니다. 서명할 기여자 라이선스 계약은 없으며, 추가할 사인오프도 없습니다.
