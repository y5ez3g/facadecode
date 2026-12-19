<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**IDE용 미니멀 에이전트 패널을 갖춘 고성능 에이전트 협업 프레임워크입니다.**

[![웹사이트](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/ko/)
[![VS Code Marketplace 설치 수](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX 다운로드](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · **한국어** · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

</div>

![VS Code의 Facade Code 패널 상단에 Lead와 Scout가 고정되어 있고, 에이전트 목록 오른쪽에 Claude Code 터미널이 열려 있습니다.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Rust로 구축한 고성능 에이전트 협업 프레임워크입니다.** 많은 에이전트를 실행하고 메시지를 원활하게 전달하도록 최적화했습니다.

일상적 사용: 에이전트 10개 기준 Framework 피크 메모리 **44 MB**. 스트레스 테스트: **노트북 한 대에서 에이전트 100개 이상**, 지속적인 메시징 부하에서도 안정적입니다.

에이전트는 사용자와 마찬가지로 다른 에이전트를 조작할 수 있습니다(Agent Use). 에이전트를 시작하고, 메시지를 보내고, 화면을 읽고, 터미널에 입력하는 등 다양한 작업을 수행합니다. 내부적으로 Claude Code, Codex 같은 CLI는 각자 PTY에서 실행되며, 에이전트와 터미널 컨트롤은 MCP를 통해 노출됩니다.

머신을 하나의 분산 에이전트 클러스터로 연결하세요(Agent Mesh). 각 머신은 자체 Facade Framework를 실행하므로 어떤 노드든 클러스터 전반의 에이전트를 관리할 수 있습니다. SSH 다중 홉 라우팅이 연결하며 중앙 컨트롤러는 없습니다.

👉 [설치 및 빠른 시작](https://facadecode.com/ko/docs/install/) · [성능](https://facadecode.com/ko/docs/performance/)

## Facade Extension

**IDE용 미니멀 에이전트 패널입니다.** Facade Extension은 Agent Panel을 추가합니다. 파일 옆에서 에이전트를 실행하고 터미널을 열 수 있습니다. 확장과 함께 자동으로 설치되는 Facade Framework가 지원합니다.

👉 [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)나 [Open VSX](https://open-vsx.org/extension/facade/facadecode)에서 설치하세요.

## 앱 통합

**이미 사용하는 앱과 통합하도록 설계되었습니다.** Facade Framework 다운로드 크기는 약 **10 MB**이며 MCP를 지원하는 어떤 앱과도 쉽게 통합할 수 있습니다. 데스크톱 앱에서 계획을 세우고 로컬에서 팀을 실행하거나, 서버에 팀을 두고 휴대폰으로 지휘하거나, Grok Bot 클라우드 컴퓨터 안에서 실행하세요.

👉 [통합 가이드](https://facadecode.com/ko/docs/integrations/)

## 피드백 및 기여

**피드백을 공유하세요.** [GitHub Issues](https://github.com/y5ez3g/facadecode/issues)에 버그를 신고하고 기능을 제안하세요.

**기여하세요.** 코드, 문서, 통합 개선에 도움을 주세요. [기여 가이드](../../../CONTRIBUTING.md)부터 시작하세요.

## 호환성

<p>
<strong>지원되는 CLI:</strong>
<a href="https://code.claude.com/docs/en/overview"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Code</a> ·
<a href="https://github.com/openai/codex"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity&nbsp;CLI</a> ·
<a href="https://dev.meta.ai/docs/muse-code"><img src="../../../extension/media/agents/muse.png" alt="" width="18" height="18">&nbsp;Muse&nbsp;Code</a> ·
<a href="https://opencode.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/opencode-dark.svg"><img src="../../../extension/media/agents/opencode-light.svg" alt="" width="18" height="18"></picture>&nbsp;OpenCode</a> ·
<a href="https://pi.dev/"><img src="../../../extension/media/agents/pi.svg" alt="" width="18" height="18">&nbsp;Pi</a> ·
<a href="https://github.com/can1357/oh-my-pi"><img src="../../../extension/media/agents/omp.png" alt="" width="18" height="18">&nbsp;Oh&nbsp;My&nbsp;Pi</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin&nbsp;CLI</a> ·
<a href="https://kiro.dev/docs/cli/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro&nbsp;CLI</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder&nbsp;CLI</a> ·
<a href="https://github.com/features/copilot/cli"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/copilot-dark.svg"><img src="../../../extension/media/agents/copilot-light.svg" alt="" width="18" height="18"></picture>&nbsp;GitHub&nbsp;Copilot&nbsp;CLI</a>
</p>

<p>
<strong>테스트한 IDE:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>테스트한 MCP 앱:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code는 독립적인 제품이며 표시된 타사 도구 제공업체와 제휴, 보증 또는 후원 관계가 아닙니다. 모든 타사 상표 및 로고는 각각의 소유자에게 속합니다.</sub>
