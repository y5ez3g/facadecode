<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**Orkestrator multi-agen untuk VS Code.**

Jalankan CLI masing-masing agen, edit kode, dan tinjau perubahan dalam jendela IDE yang sama. Gunakan akun dan langganan Anda sendiri, dan biarkan agen berkolaborasi lintas jendela dan mesin.

[![Situs web: facadecode.com](https://img.shields.io/badge/Situs%20web-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: pasang](https://img.shields.io/badge/VS%20Code%20Marketplace-pasang-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: pasang](https://img.shields.io/badge/Open%20VSX-pasang-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: unduh IDE](https://img.shields.io/badge/Releases-unduh%20IDE-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: laporkan bug](https://img.shields.io/badge/Issues-laporkan%20bug-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Español](../es/README.md) · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · **Bahasa Indonesia** · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![Tonton demo 2 menit di facadecode.com](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## Instalasi

```sh
code --install-extension facade.facadecode
```

Anda juga dapat menginstal **Facade Code** melalui [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) atau [Open VSX](https://open-vsx.org/extension/facade/facadecode). Gunakan VS Code versi desktop. Paket x64 dan arm64 tersedia untuk macOS, Linux, dan Windows.

Ekstensi ini menyertakan Facade Framework. Instal CLI di mesin yang akan menjalankan agen, lalu login di mesin tersebut jika CLI memerlukannya. Lihat [jenis CLI yang didukung](../../../extension/README.md#supported-agent-clis).

> **Jika CLI mengizinkan, secara default agen berjalan tanpa konfirmasi persetujuan.** Nonaktifkan `yolo` di mesin yang menjalankan agen agar mekanisme persetujuan dan sandbox CLI berlaku. Setelan saat ini dibaca setiap kali agen dimulai atau dilanjutkan. Lihat [petunjuk instalasi ekstensi](../../../extension/README.md#install).

## Agent Panel

**Kerjakan kode dan gunakan agen di jendela yang sama.**

Facade Code menjalankan CLI masing-masing agen di tab terminal pada area editor, di samping berkas Anda. Agen menggunakan alat dan akun dari CLI tersebut. Panel menampilkan agen yang sedang berjalan, dikelola oleh Facade Code, dan sesuai dengan filter saat ini.

- **Buka terminal dari kartu agen.** Agen tetap berjalan setelah tab terminal ditutup. Menutup tab yang disematkan juga menghapus Pin agen dari ruang kerja tersebut. Pilih kartu agen untuk membuka kembali terminalnya.
- **Periksa status agen.** Kartu menunjukkan aktivitas, hal yang memerlukan perhatian, error, atau input terakhir. Detail kartu memuat nama sesi atau judul terminal, referensi agen, waktu mulai, dan lokasi. Agen tetap berjalan saat jendela dimuat ulang.
- **Pilih folder atau worktree.** Jalankan agen di folder pilihan Anda atau buat worktree Git untuk memisahkan perubahan. Gunakan **Pin** untuk membuka kembali terminal agen atau mencoba memulihkan sesinya saat ruang kerja dibuka lagi. Pin tanpa sesi tersimpan dapat memulai agen baru menggunakan entri CLI saat ini. Untuk melanjutkan sesi yang tersimpan, pilih **Resume Agent...**. Lihat [cara kerja Pin dan Resume](../../../extension/GUIDE.md#resume-and-pin).

## Agent Use

**Bagikan tugas dan biarkan agen bekerja sama.**

Setelah CLI yang didukung terhubung ke alat MCP Facade, agen dapat menjalankan agen baru. Dalam cakupan aksesnya, agen juga dapat mencari dan menghentikan agen lain, bertukar pesan, membaca isi terminal, memasukkan teks, atau menekan tombol.

- **Mulai agen.** Minta agen memilih CLI yang telah dikonfigurasi, mesin yang dapat dijangkau, serta folder atau worktree baru untuk agen lain, lalu memberikan tugas pertama kepada agen baru tersebut.
- **Kirim pesan.** Facade Code menempelkan pesan secara utuh. Jika ada teks yang belum terkirim atau prompt yang menunggu jawaban, pengiriman menunggu hingga kolom input tersedia. Jika pesan tidak dapat dikirim, Facade Code melaporkan kegagalan. Gunakan `facade send` di terminal untuk mengirim pesan dan, bila perlu, menunggu balasannya.
- **Bantu agen yang sedang menunggu.** Anda dapat membaca isi terminal atau memasukkan jawaban. Jika agen turunan menunggu jenis input yang dikenali atau berada dalam status error selama 30 detik, Facade Code memberi tahu agen yang memulainya.

## Agent Mesh

**Agen dapat bekerja sama lintas jendela dan mesin.**

Jendela yang menggunakan direktori Facade yang sama membaca data agen yang sama dari Framework. Untuk bekerja dengan agen di mesin lain, hubungkan mesin tersebut melalui **Manage Machines...**.

- **Bekerja lintas jendela.** Filter default **Auto** menampilkan agen yang terkait dengan ruang kerja saat ini. **All** menampilkan agen yang sedang berjalan dan dikelola oleh Facade Code di mesin yang dapat dijangkau. Jika `yolo` aktif, agen dapat menggunakan alat Facade pada agen yang dapat dijangkau oleh Framework-nya. Jika dinonaktifkan, akses terbatas pada pohon agen tempat agen tersebut berada.
- **Gunakan ruang kerja jarak jauh.** Di jendela [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh), ekstensi ruang kerja berjalan di host SSH dan menggunakan berkas, alat, serta akun pada host itu. Untuk mengakses mesin lain, buat koneksi Facade dari host ruang kerja. Mesin tujuan dapat menjalankan Facade Framework dan CLI pilihan Anda tanpa VS Code. Lihat [cara menghubungkan mesin](../../../extension/GUIDE.md#machines-and-remote-windows).
- **Koordinasikan dari ponsel Anda.** Hubungkan aplikasi seluler Claude ke sesi Claude Code di komputer Anda menggunakan [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control). Sesi tersebut dapat mengoordinasikan agen lain melalui Facade Code dan melaporkan kemajuan kembali ke ponsel Anda.

<sub>Remote Control memerlukan versi Claude Code yang didukung, langganan yang memenuhi syarat, dan proses masuk dengan cakupan penuh. Lihat [persyaratan penyiapannya](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Facade Code IDE (Preview)

**Banyak proyek. Satu jendela.**

Atur proyek, worktree fitur, dan tim agen dalam bilah ruang kerja khusus. Beralih antar proyek beserta berkas dan terminal yang relevan, sementara agen terus bekerja di latar belakang.

Unduh pratinjau IDE: [macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [Semua rilis](https://github.com/y5ez3g/facadecode/releases)

IDE ini adalah fork dari VS Code yang dipasang berdampingan dengan editor Anda yang sudah ada dan tidak berbagi apa pun dengannya: pengaturan, ekstensi, dan perintah `facade` sepenuhnya terpisah. Ekstensinya berasal dari [Open VSX](https://open-vsx.org); beberapa ekstensi berpemilik Microsoft, seperti Remote Development dan C/C++, hanya dapat berjalan di build resmi Microsoft. Arsitektur dan spesifikasi tersedia di [`docs/ide/`](../../ide/).

## Membangun dari Sumber

- **Ekstensi:** Berikan [`extension/AGENTS.md`](../../../extension/AGENTS.md) kepada agen coding Anda untuk membangun paket.
- **IDE:** Berikan [`docs/ide/RELEASE.md`](../../ide/release.md) kepada agen coding Anda untuk membangun aplikasi.

Untuk panduan kontribusi dan aturan branch, lihat [`CONTRIBUTING.md`](CONTRIBUTING.md) dan [`docs/ide/ENGINEERING.md`](../../ide/engineering.md).

## Masukan

- **Bug & ide**: [GitHub Issues](https://github.com/y5ez3g/facadecode/issues), atau **Help > Report Issue** di IDE.
- **Kerentanan keamanan**: Harap laporkan secara privat sesuai dengan [`SECURITY.md`](SECURITY.md).

## Lisensi

Berlisensi MIT. Lihat [`LICENSE.txt`](../../../LICENSE.txt). IDE ini merupakan fork dari VS Code dan mempertahankan pemberitahuan lisensi MIT VS Code di [`ide/LICENSE.txt`](../../../ide/LICENSE.txt).

<sub>Facade Code adalah produk independen dan tidak berafiliasi dengan, didukung oleh, atau disponsori oleh penyedia alat pihak ketiga yang ditampilkan. Semua merek dagang dan logo pihak ketiga adalah milik pemiliknya masing-masing.</sub>
