<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="80">

# Facade Code

**Framework cộng tác đa agent hiệu năng cao với Agent Panel tối giản cho IDE.**

[![Trang web](https://img.shields.io/badge/Website-%E2%86%97-C74620?style=flat&labelColor=555555)](https://facadecode.com/vi/)
[![Lượt cài đặt từ VS Code Marketplace](https://vsmarketplacebadges.dev/installs-short/facade.facadecode.svg?label=VS%20Code%20Marketplace&labelColor=555555&color=0550AE&style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Tải xuống trên Open VSX](https://img.shields.io/open-vsx/dt/facade/facadecode?label=Open%20VSX&labelColor=555555&color=5B21B6&style=flat)](https://open-vsx.org/extension/facade/facadecode)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · **Tiếng Việt** · [Polski](../pl/README.md)

</div>

![Facade Code trong VS Code với Lead và Scout được ghim ở đầu danh sách agent và cửa sổ dòng lệnh Claude Code mở bên cạnh.](../../../docs/assets/readme/facade-code-hero.png)

## Facade Framework

**Framework cộng tác đa agent hiệu năng cao, được xây dựng bằng Rust.** Được tối ưu để chạy nhiều agent và giữ tin nhắn lưu thông liên tục.

Sử dụng hằng ngày: bộ nhớ đỉnh của Framework là **44 MB** với 10 agent. Kiểm thử áp lực: **100+ agent trên một laptop**, vẫn ổn định khi tải tin nhắn kéo dài liên tục.

Agent có thể thao tác với agent khác hệt như bạn (Agent Use): khởi chạy agent, gửi tin nhắn, đọc màn hình, nhập vào terminal và nhiều hơn nữa. Bên dưới, các CLI như Claude Code và Codex chạy trong PTY riêng, còn các điều khiển agent và terminal được cung cấp qua MCP.

Kết nối các máy của bạn thành một cụm agent phân tán duy nhất (Agent Mesh). Mỗi máy chạy Facade Framework riêng, nên mọi nút đều có thể quản lý agent trên toàn cụm. Các máy kết nối với nhau qua SSH bằng định tuyến nhiều chặng, không cần bộ điều khiển trung tâm.

👉 [Cài đặt & Hướng dẫn nhanh](https://facadecode.com/vi/docs/install/) · [Hiệu năng](https://facadecode.com/vi/docs/performance/)

## Facade Extension

**Agent Panel tối giản cho IDE của bạn.** Facade Extension thêm Agent Panel, nơi bạn có thể khởi chạy agent và mở terminal của chúng ngay bên cạnh các tệp của mình. Tiện ích chạy trên nền Facade Framework, được cài đặt tự động cùng tiện ích mở rộng.

👉 Cài đặt từ [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) hoặc [Open VSX](https://open-vsx.org/extension/facade/facadecode).

## Tích hợp ứng dụng

**Được thiết kế để tích hợp với các ứng dụng bạn đang dùng.** Facade Framework có dung lượng tải xuống khoảng **10 MB** và dễ tích hợp với mọi ứng dụng hỗ trợ MCP. Bạn có thể lập kế hoạch trong ứng dụng máy tính và chạy đội ngũ ngay trên máy, để đội ngũ chạy trên máy chủ và điều khiển từ điện thoại, hoặc chạy nó bên trong máy tính đám mây của Grok Bot.

👉 [Hướng dẫn tích hợp](https://facadecode.com/vi/docs/integrations/)

## Phản hồi & đóng góp

**Chia sẻ phản hồi.** Hãy báo cáo lỗi và đề xuất tính năng trong [GitHub Issues](https://github.com/y5ez3g/facadecode/issues).

**Đóng góp.** Hãy giúp cải thiện mã nguồn, tài liệu hoặc các tích hợp. Bắt đầu với [hướng dẫn đóng góp](../../../CONTRIBUTING.md).

## Tương thích

<p>
<strong>CLI được hỗ trợ:</strong>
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
<strong>IDE đã kiểm tra:</strong>
<a href="https://code.visualstudio.com/"><img src="../../../docs/assets/readme/vscode.png" alt="" width="18" height="18">&nbsp;VS&nbsp;Code</a> ·
<a href="https://grok.com/build"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Build</a> ·
<a href="https://devin.ai/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/devin-dark.svg"><img src="../../../extension/media/agents/devin-light.svg" alt="" width="18" height="18"></picture>&nbsp;Devin</a> ·
<a href="https://kiro.dev/"><img src="../../../extension/media/agents/kiro.svg" alt="" width="15" height="18">&nbsp;Kiro</a> ·
<a href="https://qoder.com/"><img src="../../../extension/media/agents/qoder.svg" alt="" width="18" height="18">&nbsp;Qoder</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a>
</p>

<p>
<strong>Ứng dụng MCP đã kiểm tra:</strong>
<a href="https://claude.ai/download"><img src="../../../extension/media/agents/claude.svg" alt="" width="18" height="18">&nbsp;Claude&nbsp;Desktop</a> ·
<a href="https://openai.com/codex/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/codex-dark.svg"><img src="../../../extension/media/agents/codex-light.svg" alt="" width="18" height="18"></picture>&nbsp;Codex&nbsp;Desktop</a> ·
<a href="https://antigravity.google/"><img src="../../../extension/media/agents/antigravity.png" alt="" width="18" height="18">&nbsp;Antigravity</a> ·
<a href="https://grok.com/"><picture><source media="(prefers-color-scheme: dark)" srcset="../../../extension/media/agents/grok-dark.svg"><img src="../../../extension/media/agents/grok-light.svg" alt="" width="18" height="18"></picture>&nbsp;Grok&nbsp;Bot</a>
</p>

<sub>Facade Code là một sản phẩm độc lập, không liên kết với các nhà cung cấp công cụ bên thứ ba được hiển thị và cũng không được họ xác nhận hay tài trợ. Tất cả các nhãn hiệu và logo của bên thứ ba đều thuộc về chủ sở hữu tương ứng.</sub>
