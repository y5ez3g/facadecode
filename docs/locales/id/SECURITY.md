# Kebijakan keamanan

> Ini adalah terjemahan dari [SECURITY.md](../../../SECURITY.md). Jika keduanya berbeda, yang berlaku adalah berkas bahasa Inggris.

Kebijakan ini menjelaskan apa yang dianggap sebagai kerentanan keamanan di Facade Code, cara melaporkannya, dan apa yang terjadi setelah Anda melaporkannya. Tiga produk Facade Code, yaitu Facade Framework, Facade Extension, dan Facade IDE, dikembangkan secara terbuka di [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

**Mohon jangan melaporkan kerentanan keamanan melalui issue atau pull request publik.** Laporkan secara privat, seperti yang dijelaskan di [Melaporkan kerentanan](#melaporkan-kerentanan).

## Cakupan

Kebijakan ini mencakup produk-produk Facade Code sebagaimana repositori ini membangun dan merilisnya:

- Facade Framework: program `facade` dan `facade-mcp`, layanan yang dijalankannya, dan skrip instalasinya;
- Facade Extension: ekstensi ruang kerja dan Window Component-nya, di VS Code Marketplace, Open VSX, dan GitHub Releases;
- Facade IDE, termasuk kode VS Code yang disertakannya;
- workflow yang membangun, menandatangani, dan merilisnya, serta mirror rilis yang menyajikan `facadecode.com/install.sh`, `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt`, dan berkas-berkas di bawah `facadecode.com/releases/`.

Bagian lain dari situs facadecode.com berada di luar cakupan.

Laporkan apa pun yang memungkinkan seseorang melakukan hal yang menurut spesifikasi produk tidak dapat dilakukan, dimulai dari [model keamanan](../../framework/spec/security.md) Facade Framework. Misalnya:

- pengguna OS lain menjangkau layanan Facade Anda, socket atau pipe-nya, atau berkas run agen Anda;
- agen, Guest, atau klien MCP lain bertindak sebagai agen yang berbeda, atau menjangkau agen di luar pohon pembuatannya melalui alat Facade saat YOLO nonaktif;
- token run atau kredensial lain disimpan atau ditampilkan di tempat yang menurut model keamanan tidak pernah memuatnya, seperti penyimpanan, catatan peluncuran, atau log;
- `facade machine` menambahkan atau menghapus baris `authorized_keys` yang bukan milik Facade sendiri;
- panel Facade Extension menampilkan kata-kata dari CLI, agen, atau folder sebagai HTML atau tautan perintah alih-alih teks biasa, atau memuat apa pun selain berkas yang dibundel bersamanya;
- Facade Extension mengirim data keluar dari mesin Anda selain melalui Facade Framework;
- berkas yang dirilis berbeda dari berkas yang dibangun dan diperiksa oleh workflow rilis.

Hal-hal berikut adalah desain yang terdokumentasi, bukan kerentanan, seperti yang dijelaskan bagian [Tidak dilakukan](../../framework/spec/security.md#not-done) dan [Mengapa cara kerjanya seperti ini](../../framework/spec/security.md#why-it-works-this-way) dalam model keamanan:

- **YOLO, aktif secara default.** Agen berjalan tanpa konfirmasi persetujuan dari CLI-nya, dan agen mana pun dapat menemukan, mengirim pesan ke, menghentikan, membaca, dan mengetik ke setiap agen terkelola yang dapat dijangkau Facade Code. Beginilah cara agen bekerja sama. Nonaktifkan `yolo` di `facade.json` dalam Facade home Anda untuk mempertahankan persetujuan dan sandbox milik setiap CLI, dan untuk membatasi setiap agen pada pohon pembuatannya sendiri.
- **YOLO nonaktif bukanlah sandbox.** Pengaturan ini membatasi alat Facade. CLI yang dapat menjalankan perintah tetap dapat menjalankan `facade`, yang bertindak sebagai Anda.
- **Kode yang berjalan sebagai pengguna OS Anda.** Pengguna OS adalah batasnya: proses apa pun yang berjalan sebagai Anda dapat membuka layanan Facade dan membaca berkas run-nya.
- **Mesin yang terhubung.** Mesin yang Anda hubungkan saling memercayai sama penuhnya dengan login SSH di antara mesin-mesin tersebut, dan kunci yang dipasang oleh `facade machine add` mengizinkan login penuh.
- **Perangkat lunak pihak ketiga.** CLI agen seperti Claude Code dan Codex, VS Code, ekstensi lain, dan dependensi adalah tanggung jawab vendornya masing-masing: laporkan masalah di dalamnya kepada vendornya. Laporkan di sini jika Facade Code membuatnya dapat dieksploitasi atau menyertakan versi yang terdampak.

Kelemahan yang sudah diketahui tetapi belum diputuskan tercantum di bagian [Inkonsistensi dan pertanyaan terbuka](../../framework/spec/security.md#inconsistencies-and-open-questions) dalam model keamanan, seperti token run di baris perintah. Laporkan salah satunya jika Anda dapat menunjukkan lebih dari yang tercantum di sana.

## Versi yang didukung

Perbaikan keamanan hadir dalam rilis baru dari setiap produk yang terdampak. Hanya rilis stabil terbaru yang didukung; Pre-release GitHub adalah kandidat untuk pengujian.

| Produk | Didukung | Tempat dirilis |
| --- | --- | --- |
| Facade Framework | rilis stabil terbaru | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), juga melalui skrip instalasinya |
| Facade Extension | rilis stabil terbaru | VS Code Marketplace, Open VSX, dan GitHub Releases |
| Facade IDE (pratinjau) | rilis stabil terbaru | GitHub Releases |

Setiap paket Facade Extension membawa rilis Facade Framework yang disebutkan oleh manifesnya, sehingga pengguna Facade Extension mendapatkan perbaikan Facade Framework dalam rilis Facade Extension yang baru.

## Melaporkan kerentanan

Laporkan secara privat melalui GitHub: buka [formulir laporan kerentanan](https://github.com/y5ez3g/facadecode/security/advisories/new) repositori ini, atau pilih **Report a vulnerability** di halaman [advisory keamanan](https://github.com/y5ez3g/facadecode/security/advisories) repositori ini. Hanya Anda, pemilik repositori, dan orang-orang yang diminta pemilik untuk membantu yang dapat membaca laporan tersebut.

Sertakan hal-hal berikut sebisa Anda:

- produk dan versinya, yang dapat ditemukan seperti yang ditunjukkan di [Bug dan ide](CONTRIBUTING.md#bug-dan-ide), serta sistem operasi Anda;
- apa yang dapat dilakukan penyerang, dan apa yang mereka butuhkan terlebih dahulu, seperti akses ke mesin Anda atau akun OS Anda;
- cara mereproduksinya, sesingkat mungkin, dengan bukti konsep jika Anda memilikinya;
- pengaturan yang memengaruhinya, seperti apakah YOLO aktif, CLI agen mana yang berjalan, dan mesin mana yang terhubung;
- untuk dependensi yang rentan atau kode VS Code, rilis mana yang menyertakannya dan bagaimana Facade Code menjangkaunya.

Jangan sertakan token asli, kunci, dan data milik orang lain.

## Apa yang terjadi selanjutnya

1. **Anda mendapat balasan pertama** di laporan tersebut dalam waktu 7 hari. Jika sampai saat itu Anda belum mendapat kabar, beri komentar lagi pada laporan; jika komentar itu tetap tidak dijawab, buka issue yang menyatakan bahwa ada laporan yang menunggu balasan, dan jangan cantumkan detail apa pun tentang kerentanannya di issue tersebut.
2. **Pemilik menilai laporan tersebut** bersama Anda: apakah itu kerentanan, seberapa parah, dan versi mana yang terdampak. Jika itu bukan kerentanan, Anda akan diberi tahu alasannya.
3. **Perbaikan disiapkan secara privat** dan dirilis dalam versi baru dari setiap produk yang terdampak. Targetnya adalah rilis dalam waktu 90 hari sejak laporan Anda.
4. **Perbaikan dan advisory dipublikasikan bersamaan**, setelah ada rilis yang membawa perbaikan tersebut. Lihat [Pengungkapan dan advisory](#pengungkapan-dan-advisory).

## Pengungkapan dan advisory

Facade Code menerapkan pengungkapan terkoordinasi: mohon rahasiakan kerentanan tersebut sampai advisory-nya dipublikasikan. Jika tidak ada rilis yang memperbaikinya dalam waktu 90 hari sejak laporan Anda, pemilik akan menyepakati tanggal publikasi bersama Anda.

Advisory menyebutkan versi yang terdampak dan versi yang sudah diperbaiki serta, jika berlaku, ID CVE, yang diminta oleh pemilik dari GitHub, sebuah CVE Numbering Authority. Advisory yang telah dipublikasikan ada di halaman [advisory keamanan](https://github.com/y5ez3g/facadecode/security/advisories) repositori, dan catatan rilis mencantumkan perbaikan keamanan terlebih dahulu.

## Perlindungan hukum (safe harbor)

Jika Anda meneliti dan melaporkan kerentanan dengan itikad baik sesuai kebijakan ini, pemilik tidak akan mengambil tindakan hukum terhadap Anda atas hal tersebut. Itikad baik berarti Anda:

- hanya menguji pada mesin, akun, dan agen milik Anda, atau yang Anda punya izin untuk menggunakannya;
- menjalankan eksperimen Anda di Facade home sementara, tidak pernah terhadap agen, mesin, atau data milik orang lain;
- berhenti setelah Anda menunjukkan kerentanan tersebut, dan tidak menyimpan apa pun yang Anda temukan yang bukan milik Anda;
- merahasiakan kerentanan tersebut sampai advisory-nya dipublikasikan atau sampai tanggal yang Anda sepakati tiba.

## Kredit

Advisory mencantumkan nama Anda sebagai pelapor, kecuali Anda meminta agar nama Anda tidak disebutkan.
