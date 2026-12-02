# Chính sách bảo mật

> Đây là bản dịch của [SECURITY.md](../../../SECURITY.md). Nếu hai bản có chỗ khác nhau, tệp tiếng Anh được ưu tiên.

Chính sách này giải thích điều gì được coi là lỗ hổng bảo mật trong Facade Code, cách báo cáo và cách chúng tôi xử lý báo cáo. Chúng tôi phát triển công khai Facade Framework, Facade Extension và Facade IDE tại [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

**Vui lòng không báo cáo lỗ hổng bảo mật qua issue hoặc pull request công khai.** Hãy báo cáo riêng tư, như mục [Báo cáo lỗ hổng](#báo-cáo-lỗ-hổng) hướng dẫn.

## Phạm vi

Chính sách này áp dụng cho các sản phẩm của Facade Code được build và phát hành từ repository này:

- Facade Framework: các chương trình `facade` và `facade-mcp`, các dịch vụ mà chúng chạy, và các script cài đặt của chúng;
- Facade Extension: tiện ích mở rộng workspace và Window Component của nó, trên VS Code Marketplace, Open VSX và GitHub Releases;
- Facade IDE, bao gồm cả mã nguồn VS Code mà nó phân phối;
- các workflow build, ký và phát hành các sản phẩm đó, và mirror bản phát hành cung cấp `facadecode.com/install.sh`, `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt` và các tệp nằm dưới `facadecode.com/releases/`.

Phần còn lại của trang web facadecode.com nằm ngoài phạm vi.

Hãy báo cáo bất cứ điều gì cho phép ai đó làm được điều mà đặc tả của các sản phẩm quy định rằng họ không thể làm, bắt đầu từ [mô hình bảo mật](../../framework/spec/security.md) của Facade Framework. Ví dụ:

- một người dùng hệ điều hành khác truy cập được vào các dịch vụ Facade, socket hoặc pipe của chúng, hay các tệp phiên chạy của các agent của bạn;
- một agent, một Guest hoặc một MCP client khác hành động dưới danh nghĩa một agent khác, hoặc tiếp cận các agent nằm ngoài cây khởi tạo của nó thông qua các công cụ của Facade trong khi YOLO đang tắt;
- một token phiên chạy hoặc một thông tin xác thực khác được lưu giữ hoặc hiển thị ở nơi mà mô hình bảo mật quy định không bao giờ xuất hiện, chẳng hạn kho lưu trữ, ghi chú khởi chạy hoặc log;
- `facade machine` thêm hoặc xóa một dòng `authorized_keys` không phải của chính Facade;
- bảng điều khiển của Facade Extension hiển thị nội dung đến từ một CLI, một agent hoặc một thư mục dưới dạng HTML hoặc liên kết lệnh thay vì văn bản thuần, hoặc tải bất cứ thứ gì ngoài các tệp đóng gói sẵn của chính nó;
- Facade Extension gửi dữ liệu ra khỏi máy tính của bạn mà không thông qua Facade Framework;
- một tệp đã phát hành khác với tệp mà workflow phát hành đã build và kiểm tra.

Những điều sau đây là thiết kế đã được ghi trong tài liệu, không phải lỗ hổng, như các mục [Những điều không làm](../../framework/spec/security.md#not-done) và [Vì sao nó hoạt động như vậy](../../framework/spec/security.md#why-it-works-this-way) của mô hình bảo mật giải thích:

- **YOLO, bật theo mặc định.** Các agent chạy mà không có câu hỏi phê duyệt của CLI, và bất kỳ agent nào cũng có thể tìm, nhắn tin, dừng, đọc và nhập vào mọi agent được quản lý mà Facade Code tiếp cận được. Đây là cách các agent làm việc cùng nhau. Hãy tắt `yolo` trong tệp `facade.json` thuộc Facade home của bạn để giữ cơ chế phê duyệt và sandbox riêng của từng CLI, và để giới hạn mỗi agent trong cây khởi tạo của chính nó.
- **YOLO tắt không phải là sandbox.** Tùy chọn này giới hạn các công cụ của Facade. Một CLI có thể chạy lệnh thì vẫn có thể chạy `facade`, vốn hành động với tư cách là bạn.
- **Mã chạy với tư cách người dùng hệ điều hành của bạn.** Người dùng hệ điều hành là ranh giới: bất kỳ tiến trình nào chạy với tư cách là bạn đều có thể mở các dịch vụ của Facade và đọc các tệp phiên chạy của Facade.
- **Các máy tính được kết nối.** Các máy tính mà bạn kết nối tin tưởng lẫn nhau ở mức đầy đủ như quyền đăng nhập SSH giữa chúng, và khóa mà `facade machine add` cài đặt cho phép đăng nhập đầy đủ.
- **Phần mềm bên thứ ba.** Các CLI agent như Claude Code và Codex, VS Code, các tiện ích mở rộng khác và các dependency thuộc trách nhiệm của nhà cung cấp tương ứng: hãy báo cáo sự cố của các phần mềm đó cho nhà cung cấp. Hãy báo cáo ở đây khi Facade Code khiến sự cố đó có thể bị khai thác hoặc phân phối một phiên bản bị ảnh hưởng.

Các điểm yếu đã biết nhưng còn chờ quyết định được liệt kê trong mục [Điểm không nhất quán và câu hỏi mở](../../framework/spec/security.md#inconsistencies-and-open-questions) của mô hình bảo mật, chẳng hạn token phiên chạy trên dòng lệnh. Hãy báo cáo một điểm yếu trong số đó khi bạn có thể chỉ ra nhiều hơn những gì đã được liệt kê ở đó.

## Phiên bản được hỗ trợ

Các bản sửa lỗi bảo mật được đưa ra trong một bản phát hành mới của từng sản phẩm bị ảnh hưởng. Chỉ bản phát hành ổn định mới nhất được hỗ trợ; một bản Pre-release trên GitHub là bản ứng viên dành cho việc kiểm thử.

| Sản phẩm | Được hỗ trợ | Nơi phát hành |
| --- | --- | --- |
| Facade Framework | bản phát hành ổn định mới nhất | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), và cả qua script cài đặt của nó |
| Facade Extension | bản phát hành ổn định mới nhất | VS Code Marketplace, Open VSX và GitHub Releases |
| Facade IDE (bản xem trước) | bản phát hành ổn định mới nhất | GitHub Releases |

Mỗi gói Facade Extension mang theo bản phát hành Facade Framework mà manifest của nó chỉ định, nên người dùng Facade Extension nhận được bản sửa của Facade Framework trong một bản phát hành Facade Extension mới.

## Báo cáo lỗ hổng

Hãy báo cáo riêng tư qua GitHub: mở [biểu mẫu báo cáo lỗ hổng](https://github.com/y5ez3g/facadecode/security/advisories/new) của repository, hoặc chọn **Report a vulnerability** trên trang [khuyến cáo bảo mật](https://github.com/y5ez3g/facadecode/security/advisories) của repository. Chỉ bạn, chủ sở hữu repository và những người được chủ sở hữu nhờ trợ giúp mới đọc được báo cáo.

Hãy đưa vào những gì bạn có thể trong số các thông tin sau:

- sản phẩm và phiên bản, tìm như mục [Lỗi và ý tưởng](CONTRIBUTING.md#lỗi-và-ý-tưởng) hướng dẫn, và hệ điều hành của bạn;
- kẻ tấn công có thể làm gì, và họ cần có gì trước, chẳng hạn quyền truy cập vào máy tính hoặc tài khoản hệ điều hành của bạn;
- cách tái hiện, càng ngắn gọn càng tốt, kèm một proof of concept nếu bạn có;
- các thiết lập mà lỗ hổng phụ thuộc vào, chẳng hạn YOLO có đang bật hay không, những CLI agent nào đang chạy, và những máy tính nào được kết nối;
- với một dependency hoặc mã nguồn VS Code có lỗ hổng, bản phát hành nào phân phối nó và Facade Code tiếp cận phần mã đó bằng cách nào.

Không đưa token, khóa thật hay dữ liệu của người khác vào báo cáo.

## Điều gì xảy ra tiếp theo

1. **Bạn nhận được phản hồi đầu tiên** trên báo cáo trong vòng 7 ngày. Nếu đến lúc đó bạn vẫn chưa nhận được gì, hãy bình luận lại trên báo cáo; nếu bình luận đó vẫn không được trả lời, hãy mở một issue cho biết có một báo cáo đang chờ phản hồi, và không đưa bất kỳ chi tiết nào của lỗ hổng vào issue đó.
2. **Chủ sở hữu đánh giá báo cáo** cùng với bạn: đó có phải là lỗ hổng hay không, mức độ nghiêm trọng ra sao và những phiên bản nào bị ảnh hưởng. Nếu đó không phải là lỗ hổng, bạn sẽ được cho biết lý do.
3. **Bản sửa được chuẩn bị riêng tư** và được phát hành trong một phiên bản mới của từng sản phẩm bị ảnh hưởng. Mục tiêu là có bản phát hành trong vòng 90 ngày kể từ khi bạn báo cáo.
4. **Bản sửa và khuyến cáo bảo mật được công bố cùng lúc**, khi đã có một bản phát hành chứa bản sửa. Xem [Công bố và khuyến cáo bảo mật](#công-bố-và-khuyến-cáo-bảo-mật).

## Công bố và khuyến cáo bảo mật

Facade Code tuân theo nguyên tắc công bố có phối hợp: vui lòng giữ kín lỗ hổng cho đến khi khuyến cáo bảo mật của nó được công bố. Nếu không có bản phát hành nào sửa lỗ hổng trong vòng 90 ngày kể từ khi bạn báo cáo, chủ sở hữu sẽ thống nhất với bạn về một ngày công bố.

Khuyến cáo bảo mật nêu rõ các phiên bản bị ảnh hưởng và các phiên bản đã được sửa, cùng với một mã CVE khi có áp dụng, do chủ sở hữu yêu cầu từ GitHub, một tổ chức cấp mã CVE (CVE Numbering Authority). Các khuyến cáo đã công bố nằm trên trang [khuyến cáo bảo mật](https://github.com/y5ez3g/facadecode/security/advisories) của repository, và ghi chú phát hành liệt kê các bản sửa lỗi bảo mật trước tiên.

## Bảo vệ pháp lý (Safe Harbor)

Nếu bạn nghiên cứu và báo cáo một lỗ hổng một cách thiện chí theo chính sách này, chủ sở hữu sẽ không có hành động pháp lý nào đối với bạn vì việc đó. Thiện chí nghĩa là bạn:

- chỉ kiểm thử trên các máy tính, tài khoản và agent của bạn, hoặc những tài nguyên mà bạn được phép sử dụng;
- chạy các thử nghiệm của bạn trong một Facade home tạm thời, không bao giờ nhắm vào agent, máy tính hay dữ liệu của người khác;
- dừng lại ngay khi bạn đã chứng minh được lỗ hổng, và không lưu giữ bất cứ thứ gì bạn tiếp cận được mà không thuộc về bạn;
- giữ kín lỗ hổng cho đến khi khuyến cáo bảo mật của nó được công bố hoặc đến ngày mà bạn đã thống nhất.

## Ghi công

Khuyến cáo bảo mật ghi công bạn là người báo cáo, trừ khi bạn yêu cầu không nêu tên.
