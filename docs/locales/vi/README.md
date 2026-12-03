<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**Bộ điều phối đa agent cho VS Code.**

Chạy CLI của từng agent, chỉnh sửa code và xem lại các thay đổi trong cùng một cửa sổ IDE. Sử dụng các tài khoản và gói đăng ký của riêng bạn, đồng thời để các agent cộng tác giữa các cửa sổ và máy tính.

[![Trang web: facadecode.com](https://img.shields.io/badge/Trang%20web-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: cài đặt](https://img.shields.io/badge/VS%20Code%20Marketplace-c%C3%A0i%20%C4%91%E1%BA%B7t-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: cài đặt](https://img.shields.io/badge/Open%20VSX-c%C3%A0i%20%C4%91%E1%BA%B7t-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Bản phát hành: tải về IDE](https://img.shields.io/badge/B%E1%BA%A3n%20ph%C3%A1t%20h%C3%A0nh-t%E1%BA%A3i%20v%E1%BB%81%20IDE-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Vấn đề: báo lỗi](https://img.shields.io/badge/V%E1%BA%A5n%20%C4%91%E1%BB%81-b%C3%A1o%20l%E1%BB%97i-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · **Tiếng Việt** · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![Xem bản demo 2 phút trên facadecode.com](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## Cài đặt

```sh
code --install-extension facade.facadecode
```

Bạn cũng có thể cài đặt **Facade Code** từ [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) hoặc [Open VSX](https://open-vsx.org/extension/facade/facadecode). Hãy dùng VS Code dành cho máy tính. macOS, Linux và Windows đều có gói cài đặt x64 và arm64.

Tiện ích mở rộng đi kèm Facade Framework. Hãy cài CLI trên máy sẽ chạy agent và đăng nhập trên máy đó nếu CLI yêu cầu. Xem [các loại CLI được hỗ trợ](../../../extension/README.md#supported-agent-clis).

> **Theo mặc định, nếu CLI cho phép, agent chạy mà không cần hỏi phê duyệt.** Tắt `yolo` trên máy chạy agent để dùng cơ chế phê duyệt và môi trường cách ly của CLI. Mỗi lần khởi chạy hoặc tiếp tục, agent dùng cấu hình hiện tại. Xem [hướng dẫn cài tiện ích mở rộng](../../../extension/README.md#install).

## Agent Panel

**Viết mã và làm việc với agent trong cùng một cửa sổ.**

Facade Code chạy CLI của từng agent trong một tab terminal ở vùng soạn thảo, ngay cạnh các tệp của bạn. Agent dùng công cụ và tài khoản của chính CLI đó. Bảng điều khiển hiển thị các agent đang chạy do Facade Code quản lý và phù hợp với bộ lọc hiện tại.

- **Mở terminal từ thẻ agent.** Agent tiếp tục chạy khi bạn đóng tab terminal. Khi đóng một tab đang được ghim, Pin của agent trong không gian làm việc đó cũng bị xóa. Chọn thẻ agent để mở lại terminal.
- **Theo dõi trạng thái agent.** Thẻ agent hiển thị hoạt động, yêu cầu cần xử lý, lỗi hoặc nội dung nhập gần nhất. Phần chi tiết cho biết tên phiên hoặc tiêu đề terminal, mã tham chiếu agent, thời điểm khởi chạy và vị trí làm việc. Agent tiếp tục chạy khi bạn tải lại cửa sổ.
- **Chọn thư mục hoặc worktree.** Chạy agent trong thư mục bạn chọn hoặc tạo một Git worktree để tách riêng các thay đổi. Dùng **Pin** để mở lại terminal hoặc thử khôi phục phiên khi mở lại không gian làm việc. Pin không có phiên đã lưu có thể khởi chạy agent mới theo mục CLI hiện tại. Để tiếp tục một phiên đã lưu, hãy chọn **Resume Agent...**. Xem [cách hoạt động của Pin và Resume](../../../extension/GUIDE.md#resume-and-pin).

## Agent Use

**Giao việc và cho các agent phối hợp với nhau.**

Khi một CLI được hỗ trợ kết nối với công cụ MCP của Facade, agent có thể khởi chạy các agent khác. Trong phạm vi truy cập của mình, agent cũng có thể tìm và dừng agent, trao đổi tin nhắn, đọc nội dung terminal, nhập văn bản hoặc nhấn phím.

- **Khởi chạy agent.** Yêu cầu một agent chọn CLI đã cấu hình, máy có thể kết nối, cùng thư mục hoặc worktree mới cho agent khác, rồi giao nhiệm vụ đầu tiên.
- **Gửi tin nhắn.** Facade Code dán toàn bộ tin nhắn trong một lần. Nếu có nội dung chưa gửi hoặc lời nhắc đang chờ trả lời, Facade Code đợi ô nhập trống. Nếu không gửi được, Facade Code báo lỗi. Trong terminal, bạn có thể dùng `facade send` để gửi tin nhắn và chờ câu trả lời cho tin đó nếu cần.
- **Hỗ trợ agent đang chờ.** Bạn có thể đọc nội dung terminal hoặc nhập câu trả lời. Nếu một agent con chờ loại dữ liệu đầu vào mà Facade nhận biết hoặc ở trạng thái lỗi trong 30 giây, Facade Code sẽ báo cho agent đã khởi chạy nó.

## Agent Mesh

**Phối hợp các agent trên nhiều cửa sổ và máy.**

Các cửa sổ dùng chung thư mục Facade đọc cùng dữ liệu agent từ Framework. Để làm việc với agent trên máy khác, kết nối máy đó qua **Manage Machines...**.

- **Làm việc giữa các cửa sổ.** Bộ lọc mặc định **Auto** hiển thị các agent liên quan đến không gian làm việc hiện tại. **All** hiển thị các agent đang chạy do Facade Code quản lý trên những máy có thể kết nối. Khi bật `yolo`, agent có thể thao tác với các agent mà Framework của nó truy cập được. Khi tắt, phạm vi chỉ gồm các agent trong cùng cây khởi chạy.
- **Dùng không gian làm việc từ xa.** Trong cửa sổ [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh), tiện ích mở rộng chạy trên máy chủ SSH và sử dụng tệp, công cụ và tài khoản ở đó. Để truy cập một máy khác, hãy thiết lập kết nối Facade từ máy chủ của không gian làm việc. Máy đích có thể chạy Facade Framework và CLI đã chọn mà không cần VS Code. Xem [cách kết nối với máy khác](../../../extension/GUIDE.md#machines-and-remote-windows).
- **Điều phối từ điện thoại.** Kết nối ứng dụng di động Claude với một phiên Claude Code trên máy tính của bạn bằng [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control). Phiên đó có thể điều phối các agent khác qua Facade Code và báo cáo tiến độ trở lại điện thoại của bạn.

<sub>Remote Control yêu cầu phiên bản Claude Code được hỗ trợ, gói đăng ký đủ điều kiện và đăng nhập với đầy đủ quyền hạn. Xem [các yêu cầu thiết lập](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Facade Code IDE (Preview)

**Nhiều dự án. Một cửa sổ.**

Tổ chức các dự án, feature worktree và các đội agent trong một thanh không gian làm việc chuyên dụng. Chuyển đổi giữa các dự án cùng các tệp và terminal tương ứng, trong khi các agent vẫn tiếp tục làm việc ở chế độ nền.

Tải về bản xem trước IDE: [macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [Tất cả bản phát hành](https://github.com/y5ez3g/facadecode/releases)

IDE là một bản fork của VS Code, cài đặt độc lập bên cạnh trình soạn thảo hiện tại của bạn và không dùng chung gì với nó: cài đặt, tiện ích mở rộng và lệnh `facade` hoàn toàn tách biệt. Các tiện ích mở rộng đến từ [Open VSX](https://open-vsx.org); một vài tiện ích độc quyền của Microsoft như Remote Development và C/C++ chỉ chạy trên các bản dựng chính thức của Microsoft. Kiến trúc và tài liệu đặc tả nằm trong [`docs/ide/`](../../ide/).

## Xây dựng từ mã nguồn

- **Tiện ích mở rộng:** Cung cấp [`extension/AGENTS.md`](../../../extension/AGENTS.md) cho agent lập trình của bạn để xây dựng gói tiện ích.
- **IDE:** Cung cấp [`docs/ide/RELEASE.md`](../../ide/release.md) cho agent lập trình của bạn để xây dựng ứng dụng.

Để biết các nguyên tắc đóng góp và quy tắc phân nhánh, hãy xem [`CONTRIBUTING.md`](CONTRIBUTING.md) và [`docs/ide/ENGINEERING.md`](../../ide/engineering.md).

## Phản hồi

- **Lỗi & ý tưởng:** [GitHub Issues](https://github.com/y5ez3g/facadecode/issues), hoặc **Help > Report Issue** trong IDE.
- **Lỗ hổng bảo mật:** Vui lòng báo cáo riêng tư theo hướng dẫn trong [`SECURITY.md`](SECURITY.md).

## Giấy phép

Giấy phép MIT. Xem [`LICENSE.txt`](../../../LICENSE.txt). IDE là bản fork của VS Code và giữ thông báo giấy phép MIT của VS Code trong [`ide/LICENSE.txt`](../../../ide/LICENSE.txt).

<sub>Facade Code là một sản phẩm độc lập và không liên kết với, được xác nhận bởi, hoặc được tài trợ bởi các nhà cung cấp công cụ bên thứ ba được hiển thị. Tất cả các nhãn hiệu và logo của bên thứ ba đều thuộc về chủ sở hữu tương ứng.</sub>
