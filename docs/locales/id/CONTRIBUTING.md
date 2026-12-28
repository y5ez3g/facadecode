# Berkontribusi ke Facade Code

> Ini adalah terjemahan dari [CONTRIBUTING.md](../../../CONTRIBUTING.md). Jika keduanya berbeda, yang berlaku adalah berkas bahasa Inggris.

Facade Code menjalankan CLI agen seperti Claude Code dan Codex di samping kode Anda dan memungkinkan para agen bekerja sama lintas jendela dan mesin. Kami mengembangkan dua produk secara terbuka di [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

| Produk | Deskripsi | Kode |
| --- | --- | --- |
| Facade Framework | Menjalankan CLI agen lintas mesin Anda, dengan `facade` untuk pengguna dan skrip serta `facade-mcp` untuk agen dan aplikasi | `framework/`, dalam Rust |
| Facade Extension | Menghadirkan agen-agen tersebut ke VS Code: panel agen beserta terminalnya | `extension/vscode/`, dalam TypeScript |

Panduan ini menjelaskan cara melaporkan bug atau mengusulkan ide, cara membangun dan menguji setiap produk, dan cara sebuah perubahan masuk ke `main`. Laporkan kerentanan keamanan secara privat, seperti yang dijelaskan di [SECURITY.md](SECURITY.md). Agen coding juga mengikuti [AGENTS.md](../../../AGENTS.md).

## Bug dan ide

Issue digunakan untuk bug dan ide. Untuk mempelajari cara kerja Facade Code, baca [README](README.md) dan [dokumentasi](../../README.md); kesalahan di dalamnya adalah bug seperti bug lainnya.

Cari terlebih dahulu di [issue yang sudah ada](https://github.com/y5ez3g/facadecode/issues), lalu buka sebuah issue dengan template Bug report atau Feature request.

Untuk bug, sebutkan:

- apa yang Anda lakukan, apa yang Anda harapkan, dan apa yang justru terjadi;
- produk beserta versinya, seperti yang ditunjukkan tabel di bawah, dan sistem operasi Anda;
- untuk masalah agen, CLI agen yang mana dan versi berapa;
- baris log yang menunjukkan masalah tersebut, setelah menghapus token, kunci, dan detail pribadi lainnya. Facade Framework menyimpan log-nya di `framework/logs/` di dalam Facade home Anda, yaitu `~/.facade` kecuali `FACADE_HOME` menunjuk ke folder lain.

| Produk | Tempat melihat versinya |
| --- | --- |
| Facade Framework | `facade --version`, yang mencetak `facade <build>`. |
| Facade Extension | Versi Facade Code di Extensions view (tampilan Ekstensi) VS Code |

Untuk ide, sebutkan apa yang ingin Anda capai, bukan hanya perubahan yang ada dalam pikiran Anda.

Masalah pada CLI agen itu sendiri, seperti Claude Code atau Codex, menjadi tanggung jawab vendor CLI tersebut. Laporkan di sini jika Facade Code keliru saat memulai, membaca, atau mengetik ke sebuah CLI.

## Membangun dan menguji

Setiap produk dibangun secara terpisah, dari foldernya sendiri. Tes Facade Framework dan Facade Extension terisolasi: tes tersebut menggunakan Facade home dan profil editor sementara, dengan CLI agen palsu, sehingga tidak pernah menyentuh agen, editor, atau akun CLI milik Anda sendiri. Lakukan hal yang sama saat Anda mencoba build secara manual: gunakan Facade home sementara, seperti yang ditunjukkan di [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home), dan folder editor baru.

### Facade Framework

Pasang Rust dengan [rustup](https://rustup.rs). Di `framework/`, `rustup toolchain install` memasang versi yang ditetapkan oleh `rust-toolchain.toml`. Di Windows, build Rust menggunakan toolchain MSVC.

```sh
cd framework
cargo build
cargo fmt --check
rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # di Windows, di PowerShell: scripts\test-all.ps1
```

`scripts/test-all.sh` menjalankan rangkaian tes dalam satu direktori sementara yang terisolasi. Skrip ini gagal jika ada tes yang gagal, ada penulisan ke direktori home yang terisolasi, atau proses masih berjalan setelah rangkaian tes selesai. Lihat [Pengujian Framework](../../framework/quality/testing.md#commands) untuk pemeriksaan lainnya, termasuk pemeriksaan build per commit dan uji stres.

#### Menambahkan CLI

Buat driver di `framework/crates/drivers/src/<cli>/`. Proses build mendaftarkan CLI secara otomatis.

1. Tulis [aturan](../../framework/spec/interfaces/cli-rule-format.md) di `<cli>.json`. Gunakan Rust hanya untuk perilaku yang tidak bisa dijelaskan dengan JSON.
2. Definisikan `Driver` di `mod.rs` dan implementasikan `Program`, `Tools`, dan `Reading` di sana. Anda dapat memisahkan `Tools` ke berkas `tools.rs`. Hanya metode `Launch::prepare` dan `Session::history` yang wajib Anda implementasikan.
3. Hapus data pribadi dari rekaman terminal dan simpan rekaman di `framework/crates/drivers/tests/cases/<cli>/`. Untuk setiap CLI yang didistribusikan, sertakan setidaknya satu tampilan layar yang bisa diputar ulang di `input/`. Secara default, hanya nilai `interaction` pada `expect` yang menandakan bahwa CLI menunggu masukan. Pengujian juga memvariasikan tata letak, pemberitahuan, dan gaya teks.

Saat memutar ulang rekaman, pengujian memeriksa dua hal secara terpisah. Apakah CLI menunggu masukan? Apakah tampilan layar cocok dengan pola di `controls`, `notices`, atau `lists`? Di `dialogs/`, kedua hasil yang diharapkan secara default mengikuti nilai `hold`. Anda dapat menentukannya secara terpisah dengan `wait` dan `controls`.

[Petunjuk lengkap, contoh, dan perintah pengujian (bahasa Inggris)](../../../CONTRIBUTING.md#adding-a-cli)

### Facade Extension

Pasang Node 24, versi yang disebutkan oleh `extension/.nvmrc`.

```sh
cd extension/vscode
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # di Linux: xvfb-run -a npm run test:integration
```

`npm run package` mengambil program Facade Framework dari rilis yang disebutkan oleh `facadeFrameworkVersion` di `extension/vscode/package.json`; jika perubahan Anda menyentuh `framework/`, atur `FACADE_FRAMEWORK_PROGRAMS=source` untuk membangunnya dari direktori tersebut. Rangkaian tes integrasi menjalankan VS Code resmi yang disebutkan oleh `VSCODE_EXECUTABLE`, dengan profilnya sendiri dan CLI palsu. Atur variabel tersebut di Linux dan Windows; di macOS, default-nya adalah instalasi standar. [Pengujian Extension](../../extension/quality/testing.md#commands) memuat detailnya.

### Dokumentasi

Dari root repositori, dengan Python 3.12, `python3 -B ci/check_docs.py` memeriksa bahwa setiap tautan relatif di dokumentasi mengarah ke sebuah berkas dan bahwa setiap ID aturan yang dikutip kode telah didefinisikan. Perubahan yang hanya menyentuh dokumentasi menjalankan pemeriksaan ini, bukan rangkaian tes kode, kecuali jika perubahan itu mengubah halaman yang dibaca kode: halaman API daemon dan keeper di `docs/framework/spec/interfaces/`, yang diperiksa oleh tes protokol Facade Framework, atau `docs/process/ci-acceptance.md`, yang harus sama dengan keluaran `python3 -B ci/acceptance.py table`. Di Windows, jalankan `python` dari Python 3.12 sebagai pengganti `python3`, dan jalankan perintah tabel dengan `python -X utf8 -B ci/acceptance.py table`.

## Membuat perubahan

### Sebelum memulai

- **Perilaku berawal dari spesifikasinya.** Buka issue terlebih dahulu untuk mendiskusikan perubahan perilaku, atau tunjukkan aturan yang diimplementasikan oleh perubahan tersebut. Facade Framework dan Facade Extension menspesifikasikan perilakunya sebagai aturan bernomor, seperti `NET-12` atau `PICK-3`, di [docs/framework/](../../framework/README.md) dan [docs/extension/](../../extension/README.md).
- **Antarmuka yang dipublikasikan dan data yang tersimpan memerlukan persetujuan pemilik repositori terlebih dahulu.** Hal ini mencakup protokol daemon dan keeper, basis data, ID, serta berkas yang disimpan oleh produk, seperti yang dijelaskan dalam [review kompatibilitas](../../framework/islands/engineering.md#compatibility-contracts) (ENG-8).
- **Berkas README memerlukan persetujuan pemilik terlebih dahulu**, sebelum Anda membuat, mengedit, menghapus, menerjemahkan, mengganti nama, atau memindahkan salah satunya, seperti yang dinyatakan aturan [persetujuan README](../../../AGENTS.md#readme-approval).
- **Pemilik yang memulai pembaruan dependensi.** Perubahan yang membutuhkan dependensi baru atau berbeda harus menjelaskan alasannya dan menyertakan perubahan lockfile-nya dalam commit yang sama (DEV-6).
- **Jaga tetap sederhana.** Review menerapkan [prinsip produk](../../framework/islands/engineering.md#product-principles) pemilik: buat jalur normal menjadi sangat baik terlebih dahulu; tambahkan kompleksitas hanya untuk celah keamanan atau kehilangan data di jalur normal; buat versi yang paling sederhana dan lakukan optimasi hanya setelah uji stres gagal; jangan menulis kode maupun tes untuk masalah yang belum pernah ditemui siapa pun.

### Spesifikasi, kode, dan tes bersama-sama

- Ubah terlebih dahulu aturan pemilik perilaku tersebut, lalu halaman yang mengutipnya, lalu kodenya. Dokumen diubah dalam perubahan yang sama dengan kodenya (ENG-10).
- Kutip ID aturan yang diimplementasikan atau diubah oleh suatu perubahan di komentar kode, nama tes, dan pesan commit. ID yang sudah dirilis tidak pernah digunakan ulang.
- Tes unit berubah bersama kode yang dicakupnya, dan perbaikan bug yang sudah muncul disertai tes yang gagal tanpa perbaikan tersebut (ENG-17, DEV-21). Jalankan lagi tes yang gagal secara terpisah sebelum Anda menarik kesimpulan (ENG-22).
- Facade Extension menerjemahkan setiap teks yang dibaca pengguna dalam perubahan yang sama. Lihat [Lokalisasi](#lokalisasi).

### Branch dan riwayat

Buat branch dari `main` dengan nama `feature/<number>-<name>`, menggunakan nomor berikutnya yang belum digunakan oleh branch lokal maupun remote mana pun. `main` hanya menerima merge `--no-ff`, setelah review, sehingga setiap pull request masuk sebagai merge commit.

Di Facade Framework dan Facade Extension, sebuah branch berupa garis lurus ([riwayat](../../framework/islands/engineering.md#history)):

- Branch tersebut berisi `main` lalu satu commit per island yang diubahnya: tanpa merge commit, tanpa commit pekerjaan yang belum selesai, dan tanpa `fixup!` yang tersisa saat di-merge (ENG-2). Island adalah bagian kode yang memiliki antarmukanya sendiri, yang tercantum dalam arsitektur setiap produk ([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands)); perubahan pada satu island adalah satu commit.
- Di `framework/`, setiap commit dapat dibangun, dan Cargo membiarkan `Cargo.lock` apa adanya (ENG-3). CI membangun setiap commit dari pull request yang mengubah `framework/`.
- Untuk menanggapi review, tambahkan commit `fixup! <title of the commit it fixes>`, lalu squash semua fixup dengan `git rebase --autosquash <base>` sebelum merge.

### Pesan commit

Pesan commit ditulis dalam bahasa Inggris. Untuk Facade Framework dan Facade Extension, judulnya adalah `<crate or module>: <what it does>`, seperti `daemon: …`, `panel: …`, `extension tests: …`, atau `docs/extension: …`. Isi pesan menjelaskan apa yang menjadi tanggung jawab bagian yang diubah, bagaimana bagian itu dibagi, dan perilaku apa yang berubah, serta mengutip ID aturannya. Seperti kode dan komentarnya, sebuah pesan menjelaskan apa yang dilakukan kode: tanpa kata-kata proses, seperti island, freeze, spec, atau step, dan tanpa tautan ke berkas perencanaan (ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

Contoh ini hanya menunjukkan formatnya; ini bukan perubahan sungguhan.

## Pull request

- Buka pull request ke `main`, dan sebutkan:
  - apa yang berubah dan alasannya, serta ID aturan yang diimplementasikan atau diubahnya;
  - pemeriksaan mana yang Anda jalankan, beserta hasilnya, dan mana yang tidak dapat Anda jalankan, seperti rangkaian tes integrasi di sistem operasi yang tidak Anda miliki.
- CI berjalan berdasarkan path yang diubah oleh pull request: `Framework checks` untuk `framework/`; `Extension checks` untuk `extension/`, `framework/`, dan `docs/extension/`; `Extension Remote SSH` untuk kode Facade Extension dan Facade Framework; dan `CI acceptance shadow` untuk kedua produk tersebut, dokumentasinya, dan `ci/`. Perbaiki apa yang gagal.
- Tidak ada yang masuk ke `main` tanpa review. Pemilik yang melakukan merge setiap pull request dan membuat setiap rilis.

## Lokalisasi

- **Facade Extension** menyediakan setiap teks yang dibaca pengguna dalam bahasa Inggris dan sebelas bahasa lain, `zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr`, dan `pl`, dalam perubahan yang sama dengan kode yang menampilkannya (DEV-18). Tampilkan teks melalui `vscode.l10n.t` atau `%key%` di manifes, jalankan `node scripts/l10n.mjs export`, terjemahkan teks baru di `extension/l10n/`, lalu jalankan `node scripts/l10n.mjs check` (DEV-19). Facade Framework, Facade Extension, CLI, YOLO, dan nama-nama CLI tidak diterjemahkan (DEV-20).
- **Dokumen repositori:** [docs/locales/](../README.md) berisi terjemahan README, panduan ini, dan kebijakan keamanan. Terjemahan tersebut mengikuti berkas bahasa Inggris, yang berlaku jika keduanya berbeda.

## Lisensi

Dengan berkontribusi, Anda setuju bahwa kontribusi Anda dilisensikan di bawah [lisensi MIT](../../../LICENSE.txt) proyek ini. Tidak ada perjanjian lisensi kontributor yang perlu ditandatangani dan tidak ada sign-off yang perlu ditambahkan.
