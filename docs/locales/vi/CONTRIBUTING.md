# Đóng góp cho Facade Code

> Đây là bản dịch của [CONTRIBUTING.md](../../../CONTRIBUTING.md). Nếu hai bản có chỗ khác nhau, tệp tiếng Anh được ưu tiên.

Facade Code chạy các CLI agent như Claude Code và Codex bên cạnh mã nguồn của bạn và cho phép các agent cộng tác trên nhiều cửa sổ và máy tính. Chúng tôi phát triển công khai hai sản phẩm tại [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

| Sản phẩm | Mô tả | Mã nguồn |
| --- | --- | --- |
| Facade Framework | Chạy các CLI agent trên các máy tính của bạn, với `facade` dành cho người dùng và script, còn `facade-mcp` dành cho agent và ứng dụng | `framework/`, bằng Rust |
| Facade Extension | Đưa các agent đó vào VS Code: một bảng điều khiển gồm các agent và terminal của chúng | `extension/vscode/`, bằng TypeScript |

Hướng dẫn này cho biết cách báo lỗi hoặc đề xuất ý tưởng, cách build và kiểm thử từng sản phẩm, cũng như cách một thay đổi được đưa vào `main`. Hãy báo cáo lỗ hổng bảo mật một cách riêng tư, như [SECURITY.md](SECURITY.md) hướng dẫn. Các agent lập trình cũng tuân theo [AGENTS.md](../../../AGENTS.md).

## Lỗi và ý tưởng

Issue dành cho lỗi và ý tưởng. Để tìm hiểu cách Facade Code hoạt động, hãy đọc [README](README.md) và [tài liệu](../../README.md); một sai sót trong đó cũng là một lỗi như mọi lỗi khác.

Trước tiên, hãy tìm trong [các issue hiện có](https://github.com/y5ez3g/facadecode/issues), sau đó mở một issue bằng mẫu Bug report hoặc Feature request.

Với một lỗi, hãy cho biết:

- bạn đã làm gì, kết quả bạn mong đợi và điều thực tế đã xảy ra;
- sản phẩm và phiên bản (tìm theo bảng dưới đây), cùng hệ điều hành của bạn;
- nếu là sự cố với agent, tên và phiên bản CLI agent đó;
- các dòng log cho thấy sự cố, sau khi đã loại bỏ token, khóa và các thông tin riêng tư khác. Facade Framework lưu log của mình trong `framework/logs/` bên trong Facade home của bạn, tức là `~/.facade`, trừ khi `FACADE_HOME` chỉ định một thư mục khác.

| Sản phẩm | Nơi tìm phiên bản |
| --- | --- |
| Facade Framework | `facade --version`, lệnh này in ra `facade <build>`. |
| Facade Extension | Phiên bản của Facade Code trong chế độ xem Extensions (Tiện ích mở rộng) của VS Code |

Với một ý tưởng, hãy cho biết bạn muốn hoàn thành điều gì, chứ không chỉ nêu thay đổi mà bạn đang nghĩ đến.

Sự cố nằm trong chính một CLI agent, chẳng hạn Claude Code hoặc Codex, thuộc về nhà cung cấp của CLI đó. Hãy báo cáo ở đây khi Facade Code khởi chạy, đọc hoặc nhập vào một CLI không đúng cách.

## Build và kiểm thử

Mỗi sản phẩm được build riêng, từ thư mục của nó. Các test của Facade Framework và Facade Extension được cô lập: chúng dùng các Facade home và hồ sơ trình soạn thảo tạm thời, cùng các CLI agent giả lập, nên không bao giờ ảnh hưởng đến agent, trình soạn thảo hay tài khoản CLI của chính bạn. Hãy làm tương tự khi bạn tự tay thử một bản build: dùng một Facade home tạm thời, như [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home) hướng dẫn, và các thư mục trình soạn thảo mới.

### Facade Framework

Cài đặt Rust bằng [rustup](https://rustup.rs). Trong `framework/`, `rustup toolchain install` cài đặt phiên bản được ghim trong `rust-toolchain.toml`. Trên Windows, Rust build bằng toolchain MSVC.

```sh
cd framework
cargo build
cargo fmt --check
rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # trên Windows, trong PowerShell: scripts\test-all.ps1
```

`scripts/test-all.sh` chạy bộ test trong một thư mục tạm thời riêng, được cô lập. Script báo thất bại nếu có test thất bại, có thao tác ghi vào thư mục home đã được cô lập hoặc còn tiến trình chạy sau khi bộ test kết thúc. Xem [Kiểm thử Framework](../../framework/quality/testing.md#commands) để biết các bước kiểm tra khác, bao gồm kiểm tra build theo từng commit và stress test.

#### Thêm CLI

Tạo trình điều khiển trong `framework/crates/drivers/src/<cli>/`. Quá trình biên dịch sẽ tự động đăng ký CLI.

1. Viết [quy tắc](../../framework/spec/interfaces/cli-rule-format.md) trong `<cli>.json`. Chỉ dùng Rust cho những hành vi mà JSON không thể mô tả.
2. Định nghĩa `Driver` trong `mod.rs` và triển khai `Program`, `Tools` và `Reading` tại đó. Bạn có thể tách `Tools` sang tệp `tools.rs`. Chỉ có hai phương thức bắt buộc phải tự triển khai là `Launch::prepare` và `Session::history`.
3. Xóa dữ liệu riêng tư khỏi các bản ghi màn hình terminal rồi lưu chúng vào `framework/crates/drivers/tests/cases/<cli>/`. Với mỗi CLI được phát hành, hãy thêm ít nhất một màn hình có thể phát lại vào `input/`. Theo mặc định, chỉ giá trị `interaction` của `expect` cho biết CLI đang chờ nhập liệu. Các bài kiểm thử cũng thay đổi bố cục, thông báo và kiểu chữ.

Khi phát lại, các bài kiểm thử kiểm tra riêng việc CLI có đang chờ nhập liệu hay không và màn hình có khớp với mẫu nào trong `controls`, `notices` hoặc `lists` hay không. Trong `dialogs/`, cả hai kết quả mong đợi mặc định đều lấy giá trị của `hold`. Bạn có thể đặt riêng từng kết quả bằng `wait` và `controls`.

[Hướng dẫn đầy đủ, ví dụ và lệnh kiểm thử (tiếng Anh)](../../../CONTRIBUTING.md#adding-a-cli)

### Facade Extension

Cài đặt Node 24, phiên bản mà `extension/.nvmrc` chỉ định.

```sh
cd extension/vscode
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # trên Linux: xvfb-run -a npm run test:integration
```

`npm run package` lấy các chương trình của Facade Framework từ bản phát hành mà `facadeFrameworkVersion` trong `extension/vscode/package.json` chỉ định; khi bạn có thay đổi trong `framework/`, hãy đặt `FACADE_FRAMEWORK_PROGRAMS=source` để build chúng từ chính thư mục đó. Bộ test tích hợp chạy bản VS Code chính thức mà `VSCODE_EXECUTABLE` chỉ định, với hồ sơ riêng và các CLI giả lập. Hãy đặt biến đó trên Linux và Windows; trên macOS, bản cài đặt tiêu chuẩn là mặc định. [Kiểm thử Extension](../../extension/quality/testing.md#commands) có thông tin chi tiết.

### Tài liệu

Từ thư mục gốc của repository, với Python 3.12, `python3 -B ci/check_docs.py` kiểm tra xem mọi liên kết tương đối trong tài liệu có dẫn tới một tệp hay không và mọi ID quy tắc mà mã nguồn trích dẫn đã được định nghĩa hay chưa. Một thay đổi chỉ liên quan đến tài liệu sẽ chạy bước kiểm tra này, không chạy các bộ test của mã nguồn, trừ khi nó thay đổi một trang mà mã nguồn đọc: các trang API của daemon và keeper trong `docs/framework/spec/interfaces/`, vốn được các test giao thức của Facade Framework kiểm tra, hoặc `docs/process/ci-acceptance.md`, vốn phải trùng khớp với những gì `python3 -B ci/acceptance.py table` in ra. Trên Windows, hãy chạy `python` của Python 3.12 thay cho `python3`, và chạy lệnh in bảng dưới dạng `python -X utf8 -B ci/acceptance.py table`.

## Thực hiện thay đổi

### Trước khi bắt đầu

- **Hành vi bắt đầu từ đặc tả của nó.** Hãy mở một issue để thảo luận trước về một thay đổi hành vi, hoặc chỉ ra quy tắc mà thay đổi đó triển khai. Facade Framework và Facade Extension đặc tả hành vi của mình dưới dạng các quy tắc được đánh số, chẳng hạn `NET-12` hoặc `PICK-3`, trong [docs/framework/](../../framework/README.md) và [docs/extension/](../../extension/README.md).
- **Giao diện đã công bố và dữ liệu đã lưu cần được chủ sở hữu repository phê duyệt trước.** Điều này bao gồm giao thức của daemon và keeper, cơ sở dữ liệu, các ID, và các tệp mà các sản phẩm lưu, như phần [rà soát tính tương thích](../../framework/islands/engineering.md#compatibility-contracts) nêu (ENG-8).
- **Các tệp README cần được chủ sở hữu phê duyệt trước**, trước khi bạn tạo, sửa, xóa, dịch, đổi tên hoặc di chuyển một tệp README, như quy tắc [phê duyệt README](../../../AGENTS.md#readme-approval) quy định.
- **Việc nâng cấp dependency do chủ sở hữu khởi xướng.** Một thay đổi cần dependency mới hoặc khác phải nêu rõ lý do và đưa thay đổi lockfile tương ứng vào cùng commit (DEV-6).
- **Giữ mọi thứ đơn giản.** Việc review áp dụng các [nguyên tắc sản phẩm](../../framework/islands/engineering.md#product-principles) của chủ sở hữu: trước hết hãy làm cho luồng thông thường thật xuất sắc; chỉ thêm độ phức tạp khi có lỗ hổng bảo mật hoặc mất dữ liệu trên luồng thông thường; xây dựng phiên bản đơn giản nhất và chỉ tối ưu sau khi một stress test thất bại; không viết mã hay test nào cho một vấn đề chưa ai từng gặp.

### Đặc tả, mã nguồn và test đi cùng nhau

- Trước hết hãy sửa đổi quy tắc sở hữu hành vi đó, sau đó là các trang trích dẫn quy tắc, rồi mới đến mã nguồn. Tài liệu được sửa đổi trong cùng một thay đổi với mã nguồn (ENG-10).
- Trong chú thích mã, tên test và thông điệp commit, hãy trích dẫn ID của các quy tắc mà một thay đổi triển khai hoặc sửa đổi. Một ID đã phát hành không bao giờ được dùng lại.
- Unit test thay đổi cùng với mã nguồn mà chúng bao phủ, và bản sửa cho một lỗi đã xuất hiện đi kèm một test sẽ thất bại nếu không có bản sửa đó (ENG-17, DEV-21). Hãy chạy lại riêng test bị thất bại trước khi rút ra kết luận (ENG-22).
- Facade Extension dịch mọi văn bản mà người dùng đọc trong cùng một thay đổi. Xem [Bản địa hóa](#bản-địa-hóa).

### Nhánh và lịch sử

Tạo nhánh từ `main` với tên `feature/<number>-<name>`, dùng số tiếp theo chưa được nhánh cục bộ hay nhánh từ xa nào sử dụng. `main` chỉ nhận các merge `--no-ff`, sau khi review, nên mọi pull request đều được đưa vào dưới dạng một merge commit.

Trong Facade Framework và Facade Extension, một nhánh là một đường thẳng ([lịch sử](../../framework/islands/engineering.md#history)):

- Nhánh gồm `main` rồi đến một commit cho mỗi island mà nhánh thay đổi: không có merge commit, không có commit dở dang, và không còn `fixup!` nào khi nhánh được merge (ENG-2). Một island là một phần của mã nguồn có giao diện riêng, được liệt kê trong kiến trúc của từng sản phẩm ([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands)); một thay đổi trên một island là một commit.
- Trong `framework/`, mọi commit đều build được, và Cargo giữ nguyên `Cargo.lock` (ENG-3). CI build từng commit của một pull request có thay đổi `framework/`.
- Để phản hồi một review, hãy thêm một commit `fixup! <title of the commit it fixes>`, và squash các fixup bằng `git rebase --autosquash <base>` trước khi merge.

### Thông điệp commit

Thông điệp commit được viết bằng tiếng Anh. Với Facade Framework và Facade Extension, tiêu đề có dạng `<crate or module>: <what it does>`, chẳng hạn `daemon: …`, `panel: …`, `extension tests: …` hoặc `docs/extension: …`. Phần thân cho biết phần được thay đổi đảm nhiệm những gì, được chia ra như thế nào và hành vi nào đã thay đổi, đồng thời trích dẫn các ID quy tắc. Giống như mã nguồn và chú thích của nó, một thông điệp nói lên điều mà mã nguồn làm: không có từ ngữ chỉ quy trình, chẳng hạn island, freeze, spec hay step, và không có liên kết tới các tệp kế hoạch (ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

Ví dụ này chỉ minh họa định dạng; đây không phải là một thay đổi thật.

## Pull request

- Mở pull request nhắm vào `main`, và cho biết:
  - những gì thay đổi và vì sao, cùng ID của các quy tắc mà nó triển khai hoặc sửa đổi;
  - bạn đã chạy những bước kiểm tra nào, kèm kết quả, và những bước nào bạn không chạy được, chẳng hạn bộ test tích hợp trên một hệ điều hành mà bạn không có.
- CI chạy theo các đường dẫn mà một pull request thay đổi: `Framework checks` cho `framework/`; `Extension checks` cho `extension/`, `framework/` và `docs/extension/`; `Extension Remote SSH` cho mã nguồn của Facade Extension và Facade Framework; và `CI acceptance shadow` cho cả hai sản phẩm, tài liệu của chúng và `ci/`. Hãy sửa những gì thất bại.
- Không có gì vào được `main` mà không qua review. Chủ sở hữu merge mọi pull request và thực hiện mọi bản phát hành.

## Bản địa hóa

- **Facade Extension** phân phối mọi văn bản mà người dùng đọc bằng tiếng Anh và mười một ngôn ngữ khác, `zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr` và `pl`, trong cùng một thay đổi với đoạn mã hiển thị văn bản đó (DEV-18). Hãy đưa văn bản qua `vscode.l10n.t` hoặc một `%key%` trong manifest, chạy `node scripts/l10n.mjs export`, dịch các văn bản mới trong `extension/l10n/`, rồi chạy `node scripts/l10n.mjs check` (DEV-19). Facade Framework, Facade Extension, CLI, YOLO và tên của các CLI được giữ nguyên, không dịch (DEV-20).
- **Tài liệu của repository:** [docs/locales/](../README.md) chứa bản dịch của README, hướng dẫn này và chính sách bảo mật. Các bản dịch bám theo các tệp tiếng Anh, và tệp tiếng Anh được ưu tiên ở những chỗ hai bên khác nhau.

## Giấy phép

Khi đóng góp, bạn đồng ý rằng phần đóng góp của bạn được cấp phép theo [giấy phép MIT](../../../LICENSE.txt) của dự án. Không có thỏa thuận cấp phép cho người đóng góp nào cần ký, và không có dòng sign-off nào cần thêm.
