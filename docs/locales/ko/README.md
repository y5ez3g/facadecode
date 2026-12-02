<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**VS Code를 위한 멀티 에이전트 오케스트레이터.**

같은 IDE 창에서 각 에이전트의 CLI를 실행하고 코드를 편집하며 변경 사항을 검토할 수 있습니다. 자신의 계정과 구독을 그대로 사용하면서 에이전트가 여러 창과 머신에서 협업하게 할 수 있습니다.

[![웹사이트: facadecode.com](https://img.shields.io/badge/%EC%9B%B9%EC%82%AC%EC%9D%B4%E3%83%88-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: 설치](https://img.shields.io/badge/VS%20Code%20Marketplace-%EC%84%A4%EC%B9%98-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: 설치](https://img.shields.io/badge/Open%20VSX-%EC%84%A4%EC%B9%98-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: IDE 다운로드](https://img.shields.io/badge/Releases-IDE%20%EB%8B%A4%EC%9A%B4%EB%A1%9C%EB%93%9C-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: 버그 신고](https://img.shields.io/badge/Issues-%EB%B2%84%EA%B7%B8%20%EC%8B%A0%EA%B3%A0-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · **한국어** · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![facadecode.com에서 2분 데모 영상 보기](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## 설치

```sh
code --install-extension facade.facadecode
```

[VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) 또는 [Open VSX](https://open-vsx.org/extension/facade/facadecode)에서 **Facade Code**를 설치할 수도 있습니다. 데스크톱용 VS Code를 사용하세요. macOS, Linux, Windows용 패키지를 각각 x64와 arm64로 제공합니다.

확장 프로그램에는 Facade Framework가 포함되어 있습니다. 에이전트를 실행할 머신에 사용할 CLI를 설치하고, 필요한 경우 해당 머신에서 로그인하세요. [지원되는 CLI 유형](../../../extension/README.md#supported-agent-clis)을 참조하세요.

> **CLI가 허용하는 경우 에이전트는 기본적으로 승인 프롬프트 없이 실행됩니다.** 에이전트를 실행하는 머신에서 `yolo`를 끄면 CLI 자체의 승인 절차와 샌드박스가 적용됩니다. 에이전트를 시작하거나 재개할 때마다 현재 설정을 읽습니다. [확장 프로그램 설치 안내](../../../extension/README.md#install)를 참조하세요.

## Agent Panel

**같은 창에서 코드를 편집하고 에이전트와 작업하세요.**

Facade Code는 편집기 영역의 터미널 탭에서 에이전트 CLI를 실행합니다. 각 CLI의 도구와 계정을 그대로 사용합니다. 패널에는 Facade Code가 관리하는 실행 중 에이전트 가운데 현재 필터에 맞는 에이전트가 표시됩니다.

- **카드에서 터미널 열기.** 터미널 탭을 닫아도 에이전트는 계속 실행됩니다. Pin한 탭을 닫으면 작업 영역에서 해당 에이전트의 Pin도 해제됩니다. 카드를 선택하면 터미널을 다시 열 수 있습니다.
- **에이전트 상태 확인.** 카드는 에이전트의 작업 상태, 확인이 필요한 사항, 오류 또는 최근 입력을 보여 줍니다. 세부 정보에는 세션 이름이나 터미널 제목, 에이전트 참조, 시작 시각 및 위치가 표시됩니다. 창을 다시 로드해도 에이전트는 계속 실행됩니다.
- **폴더 및 작업 트리 선택.** 원하는 폴더에서 에이전트를 실행하거나 Git 작업 트리를 만들어 코드 변경을 분리할 수 있습니다. 에이전트를 **Pin**하면 작업 영역을 다시 열 때 터미널을 열거나 세션 복원을 시도합니다. 저장된 세션이 없는 Pin은 현재 CLI 항목을 사용해 새 에이전트를 시작할 수 있습니다. 저장된 세션을 이어서 사용하려면 **Resume Agent...** 명령을 선택하세요. [Pin 및 Resume 동작](../../../extension/GUIDE.md#resume-and-pin)을 참조하세요.

## Agent Use

**에이전트끼리 작업을 나누고 협업하세요.**

지원되는 CLI가 Facade의 MCP 도구에 연결되면 에이전트는 새 에이전트를 시작할 수 있습니다. 접근 범위 안에 있는 에이전트는 찾거나 중지할 수 있고, 메시지를 주고받거나 터미널을 읽고 조작할 수도 있습니다.

- **에이전트 시작.** 에이전트에게 새 에이전트용으로 구성된 CLI, 연결 가능한 머신, 폴더 또는 새 작업 트리를 선택하고 첫 작업을 맡기도록 요청할 수 있습니다.
- **메시지 전송.** Facade Code는 메시지를 한 번에 붙여넣습니다. 보내지 않은 입력이나 응답 대기 중인 프롬프트가 있으면 입력란이 빌 때까지 기다리고, 전송하지 못하면 실패를 알립니다. 터미널에서 `facade send`로 메시지를 보내고 해당 메시지의 답장을 기다릴 수도 있습니다.
- **대기 중인 에이전트 지원.** 터미널 화면을 확인하고 응답을 입력할 수 있습니다. 하위 에이전트가 인식할 수 있는 종류의 입력을 30초간 기다리거나 오류 상태가 30초간 지속되면, Facade Code는 해당 에이전트를 시작한 에이전트에 알림을 보냅니다.

## Agent Mesh

**여러 창과 머신에서 에이전트가 함께 작업할 수 있습니다.**

같은 Facade 홈을 사용하는 창은 Framework의 같은 에이전트 기록을 사용합니다. 다른 머신의 에이전트와 협업하려면 **머신 관리...**에서 연결하세요.

- **여러 창에서 협업.** 기본 필터인 **자동**에는 현재 작업 영역과 관련된 에이전트가 표시됩니다. **모두**에는 Facade Code가 관리하는 에이전트 중 연결 가능한 머신에서 실행 중인 에이전트가 표시됩니다. `yolo`가 켜져 있으면 Framework에서 접근 가능한 에이전트를 조작할 수 있습니다. 끄면 같은 생성 트리에 속한 에이전트에만 접근할 수 있습니다.
- **원격 작업 영역 사용.** [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh) 창에서 작업 영역 확장 프로그램은 SSH 호스트에서 실행되며, 해당 호스트의 파일, 도구, 계정을 사용합니다. 다른 머신을 사용하려면 작업 영역 호스트에서 Facade로 연결하세요. 연결 대상 머신에서는 VS Code가 없어도 Facade Framework와 사용할 CLI를 실행할 수 있습니다. [머신 연결 방법](../../../extension/GUIDE.md#machines-and-remote-windows)을 참조하세요.
- **휴대폰에서 조정.** [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control)을 사용하여 휴대폰의 Claude 앱을 컴퓨터의 Claude Code 세션에 연결하세요. 해당 세션이 Facade Code를 통해 다른 에이전트를 조정하고 진행 상황을 휴대폰으로 보고합니다.

<sub>Remote Control을 사용하려면 지원되는 Claude Code 버전, 적격 구독 및 전체 범위 로그인이 필요합니다. [설정 요구 사항](https://code.claude.com/docs/en/remote-control#requirements)을 참조하세요.</sub>

## Facade Code IDE (Preview)

**여러 프로젝트. 하나의 창.**

전용 작업 영역 표시줄에서 프로젝트, 기능 브랜치의 작업 트리, 에이전트 팀을 정리할 수 있습니다. 프로젝트를 바꾸면 관련 파일과 터미널도 함께 바뀝니다. 에이전트는 백그라운드에서 계속 실행됩니다.

IDE 미리 보기 다운로드: [macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [모든 릴리스](https://github.com/y5ez3g/facadecode/releases)

이 IDE는 기존 편집기와 함께 별도로 설치되는 VS Code의 포크로, 설정, 확장 프로그램 및 `facade` 명령을 전혀 공유하지 않습니다. 확장 프로그램은 [Open VSX](https://open-vsx.org)에서 제공되며, Remote Development 및 C/C++ 같은 일부 Microsoft 독점 확장 프로그램은 공식 Microsoft 빌드에서만 실행됩니다. 아키텍처 및 사양은 [`docs/ide/`](../../ide/)에 있습니다.

## 소스에서 빌드

- **확장 프로그램:** 패키지를 빌드하려면 코딩 에이전트에게 [`extension/AGENTS.md`](../../../extension/AGENTS.md)를 제공하세요.
- **IDE:** 애플리케이션을 빌드하려면 코딩 에이전트에게 [`docs/ide/RELEASE.md`](../../ide/release.md)를 제공하세요.

기여 가이드라인 및 브랜치 규칙에 대한 자세한 내용은 [`CONTRIBUTING.md`](CONTRIBUTING.md) 및 [`docs/ide/ENGINEERING.md`](../../ide/engineering.md)를 참조하세요.

## 피드백

- **버그 및 제안:** [GitHub Issues](https://github.com/y5ez3g/facadecode/issues) 또는 IDE의 **Help > Report Issue (도움말 > 문제 보고)**.
- **보안 취약점:** [`SECURITY.md`](SECURITY.md)에 따라 비공개로 보고해 주세요.

## 라이선스

MIT 라이선스입니다. [`LICENSE.txt`](../../../LICENSE.txt)를 참조하세요. IDE는 VS Code의 포크이며, VS Code의 MIT 고지는 [`ide/LICENSE.txt`](../../../ide/LICENSE.txt)에 유지됩니다.

<sub>Facade Code는 독립적인 제품이며 표시된 타사 도구 제공업체와 제휴, 보증 또는 후원 관계가 아닙니다. 모든 타사 상표 및 로고는 각각의 소유자에게 속합니다.</sub>
