# 보안 정책

> 이 문서는 [SECURITY.md](../../../SECURITY.md)의 번역입니다. 두 파일의 내용이 다르면 영어 파일이 우선합니다.

이 정책은 Facade Code에서 무엇이 보안 취약점에 해당하는지, 취약점을 어떻게 신고하는지, 신고한 뒤에 어떤 일이 일어나는지를 설명합니다. Facade Code의 세 제품인 Facade Framework, Facade Extension, Facade IDE는 [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode)에서 공개적으로 개발됩니다.

**보안 취약점을 공개 이슈나 풀 리퀘스트로 신고하지 말아 주세요.** [취약점 신고](#취약점-신고)에 안내된 대로 비공개로 신고해 주세요.

## 범위

이 정책은 이 저장소가 빌드하고 릴리스하는 형태의 Facade Code 제품을 다룹니다.

- Facade Framework: `facade`와 `facade-mcp` 프로그램, 이 프로그램들이 실행하는 서비스, 그리고 그 설치 스크립트
- Facade Extension: VS Code Marketplace, Open VSX, GitHub Releases에 배포되는 작업 영역 확장과 그 Window Component(Facade Code 창 구성 요소)
- Facade IDE(함께 제공하는 VS Code 코드 포함)
- 이 제품들을 빌드, 서명, 릴리스하는 워크플로, 그리고 `facadecode.com/install.sh`, `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt`와 `facadecode.com/releases/` 아래의 파일을 제공하는 릴리스 미러

facadecode.com 사이트의 나머지 부분은 범위에 포함되지 않습니다.

Facade Framework의 [보안 모델](../../framework/spec/security.md)을 비롯해 제품 사양이 불가능하다고 정한 일을 누군가가 할 수 있게 되는 문제라면 무엇이든 신고해 주세요. 예를 들면 다음과 같습니다.

- 다른 OS 사용자가 본인의 Facade 서비스, 그 소켓이나 파이프, 또는 본인 에이전트의 실행별 파일에 접근하는 경우
- 에이전트, Guest 또는 다른 MCP 클라이언트가 다른 에이전트로 행세하거나, YOLO가 꺼져 있을 때 Facade의 도구를 통해 자신의 생성 트리 밖에 있는 에이전트에 도달하는 경우
- 실행 토큰이나 다른 자격 증명이 스토어, 실행 메모, 로그처럼 보안 모델상 절대 보관되거나 표시되지 않는 곳에 보관되거나 표시되는 경우
- `facade machine`이 Facade 자신의 것이 아닌 `authorized_keys` 줄을 추가하거나 제거하는 경우
- Facade Extension의 패널이 CLI, 에이전트 또는 폴더에서 온 텍스트를 일반 텍스트가 아닌 HTML이나 명령 링크로 표시하거나, 자체 번들 파일 외의 것을 로드하는 경우
- Facade Extension이 Facade Framework를 거치지 않고 데이터를 본인 머신 밖으로 보내는 경우
- 릴리스된 파일이 릴리스 워크플로가 빌드하고 검사한 파일과 다른 경우

다음은 취약점이 아니라 문서화된 설계이며, 보안 모델의 [하지 않는 것](../../framework/spec/security.md#not-done)과 [이렇게 작동하는 이유](../../framework/spec/security.md#why-it-works-this-way)에서 설명합니다.

- **기본으로 켜져 있는 YOLO.** 에이전트는 CLI의 승인 프롬프트 없이 실행되며, 어떤 에이전트든 Facade Code가 도달할 수 있는 모든 관리 대상 에이전트를 찾고, 메시지를 보내고, 중지하고, 읽고, 입력할 수 있습니다. 이것이 에이전트들이 협업하는 방식입니다. 각 CLI 자체의 승인과 샌드박스를 유지하고 각 에이전트를 자신의 생성 트리로 제한하려면, Facade home의 `facade.json`에서 `yolo`를 끄세요.
- **YOLO 끄기는 샌드박스가 아닙니다.** YOLO를 끄면 Facade의 도구가 제한됩니다. 명령을 실행할 수 있는 CLI는 여전히 본인으로서 동작하는 `facade`를 실행할 수 있습니다.
- **본인의 OS 사용자로 실행되는 코드.** 경계는 OS 사용자입니다. 본인으로 실행되는 프로세스는 무엇이든 Facade의 서비스를 열고 실행별 파일을 읽을 수 있습니다.
- **연결된 머신.** 연결한 머신들은 서로의 SSH 로그인만큼 완전하게 서로를 신뢰하며, `facade machine add`가 설치하는 키는 완전한 로그인을 허용합니다.
- **타사 소프트웨어.** Claude Code, Codex 같은 에이전트 CLI, VS Code, 다른 확장, 의존성은 각 제공업체의 책임입니다. 이들의 문제는 제공업체에 신고하세요. Facade Code가 그 문제를 악용할 수 있게 만들거나 영향을 받는 버전을 함께 제공하는 경우에는 여기에 신고하세요.

알려져 있지만 아직 결정되지 않은 약점은 명령줄의 실행 토큰처럼 보안 모델의 [불일치와 미해결 문제](../../framework/spec/security.md#inconsistencies-and-open-questions)에 나열되어 있습니다. 그곳에 나열된 것보다 더 많은 것을 보여 줄 수 있다면 신고해 주세요.

## 지원 버전

보안 수정은 영향을 받는 각 제품의 새 릴리스로 제공됩니다. 최신 안정 릴리스만 지원되며, GitHub의 Pre-release는 테스트용 후보입니다.

| 제품 | 지원 대상 | 릴리스 위치 |
| --- | --- | --- |
| Facade Framework | 최신 안정 릴리스 | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), 설치 스크립트로도 제공 |
| Facade Extension | 최신 안정 릴리스 | VS Code Marketplace, Open VSX, GitHub Releases |
| Facade IDE(미리 보기) | 최신 안정 릴리스 | GitHub Releases |

각 Facade Extension 패키지에는 매니페스트가 지정하는 Facade Framework 릴리스가 들어 있습니다. 따라서 Facade Extension 사용자는 Facade Framework의 수정을 새 Facade Extension 릴리스로 받습니다.

## 취약점 신고

GitHub를 통해 비공개로 신고해 주세요. 저장소의 [취약점 신고 양식](https://github.com/y5ez3g/facadecode/security/advisories/new)을 열거나, [보안 권고](https://github.com/y5ez3g/facadecode/security/advisories) 페이지에서 **Report a vulnerability**를 선택하세요. 신고는 신고자 본인, 저장소 소유자, 그리고 소유자가 도움을 요청한 사람만 읽을 수 있습니다.

가능한 범위에서 다음 내용을 포함해 주세요.

- 제품과 버전([버그와 아이디어](CONTRIBUTING.md#버그와-아이디어)에 나온 방법으로 확인), 그리고 운영 체제
- 공격자가 할 수 있는 일과 그 전에 필요한 것(예: 본인의 머신이나 OS 계정에 대한 접근)
- 재현 방법(가능한 한 간단하게), 그리고 개념 증명이 있다면 그것도
- 의존하는 설정(예: YOLO가 켜져 있는지, 어떤 에이전트 CLI가 실행되는지, 어떤 머신이 연결되어 있는지)
- 취약한 의존성이나 VS Code 코드라면 어떤 릴리스가 그것을 포함하는지, 그리고 Facade Code가 그것에 어떻게 도달하는지

실제 토큰, 키, 다른 사람의 데이터는 빼 주세요.

## 신고 후 진행 과정

1. **첫 회신**은 7일 이내에 신고 안에서 받게 됩니다. 그때까지 아무 소식이 없으면 신고에 다시 댓글을 남겨 주세요. 그래도 답이 없으면 신고가 회신을 기다리고 있다는 이슈를 열되, 취약점의 세부 사항은 이슈에 전혀 넣지 마세요.
2. **소유자가 신고자와 함께 신고를 평가합니다.** 취약점인지, 얼마나 심각한지, 어떤 버전에 영향을 주는지를 평가합니다. 취약점이 아니라면 그 이유를 알려 드립니다.
3. **수정은 비공개로 준비되며**, 영향을 받는 각 제품의 새 버전으로 릴리스됩니다. 신고 후 90일 이내의 릴리스를 목표로 합니다.
4. **수정과 보안 권고는 함께 게시됩니다.** 게시는 수정을 담은 릴리스가 나온 뒤에 이루어집니다. [공개와 보안 권고](#공개와-보안-권고)를 참고하세요.

## 공개와 보안 권고

Facade Code는 조율된 공개를 따릅니다. 보안 권고가 게시될 때까지 취약점을 비공개로 유지해 주세요. 신고 후 90일 이내에 이를 수정하는 릴리스가 나오지 않으면, 소유자가 신고자와 게시 날짜를 합의합니다.

보안 권고에는 영향을 받는 버전과 수정된 버전, 그리고 해당하는 경우 CVE ID가 기재됩니다. CVE ID는 소유자가 CVE 번호 부여 기관인 GitHub에 요청합니다. 게시된 보안 권고는 저장소의 [보안 권고](https://github.com/y5ez3g/facadecode/security/advisories) 페이지에 있으며, 릴리스 노트에는 보안 수정이 가장 먼저 나열됩니다.

## 세이프 하버

이 정책에 따라 선의로 취약점을 조사하고 신고하면, 소유자는 그 일로 신고자에게 법적 조치를 취하지 않습니다. 선의란 다음을 지키는 것을 뜻합니다.

- 본인 소유이거나 사용 허가를 받은 머신, 계정, 에이전트에서만 테스트합니다.
- 실험은 임시 Facade home에서 하며, 다른 사람의 에이전트, 머신, 데이터를 대상으로는 절대 하지 않습니다.
- 취약점을 보여 준 시점에서 멈추고, 그 과정에서 접한 것 중 본인 소유가 아닌 것은 아무것도 보관하지 않습니다.
- 보안 권고가 게시되거나 합의한 날짜가 될 때까지 취약점을 비공개로 유지합니다.

## 크레딧

이름을 밝히지 말아 달라고 요청하지 않는 한, 보안 권고에 신고자로 이름이 기재됩니다.
