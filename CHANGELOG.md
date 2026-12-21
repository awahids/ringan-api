# Changelog

Semua perubahan penting pada Ringan API dicatat di file ini.
Formatnya mengikuti [Keep a Changelog](https://keepachangelog.com/id-ID/1.1.0/) dan versi mengikuti [Semantic Versioning](https://semver.org/lang/id/).

Bagian **[Unreleased]** berisi perubahan yang sudah ada di kode tapi belum dirilis. Saat rilis, `npm run release -- <versi>` mengubahnya menjadi nomor versi beserta tanggal.

## [Unreleased]

## [1.4.1] - 2026-12-21

### Diperbaiki
- **macOS: aplikasi gagal dibuka dengan pesan "Server berhenti (kode None)".** macOS menghentikan Node bawaan aplikasi karena tanda tangannya tidak mengizinkan JIT. Kini aplikasi dibuka dan dicek langsung dari file `.dmg` di setiap build. Jika masih memakai 1.4.0 di Mac, unduh versi ini dari halaman rilis (notifikasi update tidak muncul karena aplikasi 1.4.0 tidak bisa jalan), atau jalankan sekali di Terminal: `codesign --force --deep --sign - "/Applications/Ringan API.app"`.
- Layar error saat server gagal jalan kini menyebut penyebab penghentiannya.

## [1.4.0] - 2026-12-18

### Diubah
- **Aplikasi desktop pindah dari Electron ke Tauri.** Jendela memakai WebView bawaan sistem (WebView2 di Windows, WebKit di macOS), sehingga installer jauh lebih kecil dan aplikasi lebih hemat memori. Server lokal tetap sama (dijalankan oleh Node yang dibundel), dan data tetap di folder yang sama (`%APPDATA%\Ringan API\data`, `~/Library/Application Support/Ringan API/data`), jadi koleksi lama langsung terbaca.
- **CLI `ringan` ditulis ulang dalam Rust**: satu file executable (~5 MB) tanpa perlu Node.js, tersedia untuk Windows, macOS, dan Linux di halaman rilis. Opsi, output, laporan (JSON/JUnit/HTML), export, dan exit code sama seperti sebelumnya; script koleksi (pm.*, bru.*, CryptoJS, `pm.sendRequest`) berjalan di QuickJS dengan batas waktu dan memori.
- Versi portable Windows kini berupa file `.zip` (ekstrak, lalu jalankan `Ringan API.exe`).
- API key AI di versi desktop dienkripsi AES-256-GCM dengan kunci yang disimpan di Windows Credential Manager / macOS Keychain. **API key yang disimpan di versi Electron perlu dimasukkan ulang sekali** di Pengaturan AI.

### Dihapus
- Shell Electron dan CLI Node (`bin/ringan.js`). Untuk CI, unduh binary `ringan` dari halaman rilis atau build dengan `cargo build --release` di folder `cli/`.

## [1.3.0] - 2026-12-17

### Ditambahkan
- **Tab Auth menampilkan auth yang diwarisi**: saat auth request = Inherit, token/kredensial dari koleksi atau folder tampil (read-only) di tab Auth request.
- **Pratinjau nilai variabel di tab Auth**: `{{accessToken}}` dkk. tampil dengan nilainya saat ini (disamarkan, ada tombol Tampilkan) atau "belum ada" jika belum terisi.
- **Auto-refresh token**: di pengaturan koleksi (tab Auth) pilih request login; jika request lain ditolak (default 401), login dijalankan otomatis lalu request diulang sekali. Berlaku di aplikasi, Runner, skenario, dan CLI. Template "Login → token" mengaktifkannya secara default.
- **Pratinjau variabel di tab Auth diperbarui otomatis** setelah request Login, script, atau skenario berjalan, tanpa perlu membuka ulang tab.
- **Tombol "▶ Jalankan skenario" di notifikasi** setelah membuat koleksi dari template yang punya skenario.
- **Status token di atas request**: satu baris di bawah URL menunjukkan auth yang dipakai dan apakah token terisi, belum ada, atau kedaluwarsa (membaca `exp` pada JWT), lengkap dengan tombol untuk menjalankan request login. Klik untuk membuka tab Auth.
- **Ringkasan hasil di atas response**: satu kalimat berwarna (hijau/kuning/merah) yang menjawab berhasil atau tidak dan kenapa, mis. "2 dari 5 test gagal" atau "Server membalas 401 — token ditolak…". Klik untuk membuka tab Tests.
- **JSON berwarna** di editor body request (langsung saat mengetik, termasuk `{{variabel}}`), editor Schema, dan tampilan Raw response.
- **Saran perbaikan di bawah ringkasan hasil**: setiap error atau respons 4xx/5xx diterjemahkan menjadi langkah konkret dengan tombol aksi, mis. koneksi ditolak → "Edit URL", token kosong atau 401 → "Jalankan login", TLS self-signed → "Buka Pengaturan", 405 menyebut method yang diizinkan, 429 menyebut waktu tunggu, 415/400 → buka tab Body.
- **Script gaya Postman** (pre-request & post-response JavaScript) jauh lebih lengkap:
  - `pm.sendRequest` (dengan `await` atau callback), mis. ambil token sebelum request. Request dikirim lewat jalur yang sama dengan request biasa dan memakai pengaturan timeout/TLS yang sama.
  - `pm.request.url` (query, path), `pm.request.body.update`, `pm.response.to.be.*` / `to.have.jsonBody`, `pm.cookies`, `pm.info.eventName`, `pm.execution`, dan `toObject()` di semua scope variabel.
  - API lama Postman: `postman.setEnvironmentVariable`, `tests["..."] = ...`, `responseBody`, `responseCode`.
  - `CryptoJS` (SHA256, SHA1, MD5, HMAC, Base64/Hex/Utf8) untuk tanda tangan request, juga lewat `require("crypto-js")`.
  - Snippet siap pakai (ambil token, set header, HMAC, `pm.test`) dan ringkasan API di editor script.
- **Perbaiki dengan AI**: saat request gagal (error, status 4xx/5xx, script error, atau test gagal) tombol "✦ Perbaiki dengan AI" muncul di bawah ringkasan hasil. AI membaca error, response, script, dan request yang terkirim, lalu mengusulkan perubahan (method, URL, header, body, auth, script, tests, assertion) yang ditampilkan sebagai diff. Klik **Terapkan** atau **Terapkan & kirim ulang**, dan **Urungkan** untuk membatalkan. Nilai rahasia tetap disamarkan dan usulan yang berisi `***` tidak diterapkan.
- `pm.response.json()` pada response yang bukan JSON kini menjelaskan status dan awal isi response.
- **Warna sintaks** juga di editor script dan tests (selain body JSON dan schema): keyword, string, angka, komentar, fungsi, objek `pm`/`bru`, dan `{{variabel}}` diberi warna berbeda (tema terang & gelap).
- **Script per folder**: pre-request, post-response, dan tests di tingkat folder (urutan koleksi → folder → request). Ikut tersimpan di `folder.bru`, dan ikut saat import/export Postman dan Bruno JSON.

### Diubah
- **Tur pengantar tidak lagi menghalangi**: klik di area gelap menutupnya, tidak muncul otomatis jika sudah punya koleksi sendiri, dan tidak muncul lagi setelah koleksi pertama dibuat.

### Diperbaiki
- Nama variabel yang tidak sengaja diberi spasi di awal/akhir (mis. `"APP_SECRET "`) kini tetap ditemukan oleh `{{APP_SECRET}}` dan `pm.environment.get("APP_SECRET")`.
- Pesan error yang lebih jelas saat `pm.environment.get` tidak menemukan variabel: menyebut environment aktif, atau memberi tahu jika belum ada environment yang dipilih.

## [1.2.0] - 2026-11-26

### Ditambahkan
- **Skenario tanpa kode**: susun alur berurutan (mis. login → buat data → ambil → ubah → hapus) dengan seret-lepas, tentukan status yang diharapkan (`200`, `2xx`, `200,201`), dan ambil nilai dari body/header/status response menjadi `{{variabel}}` untuk langkah berikutnya. Skenario ikut tersimpan di folder `.bru` (`ringan-scenarios.json`) dan bisa dijalankan dari CLI: `ringan run <sumber> --scenario "<nama>"`.
- **Tampilan response**: mode Tree (klik key menyalin path, klik nilai menyalin nilai) dan Tabel (urut, cari, untuk array of object), preview gambar, PDF, dan HTML, serta XML yang dirapikan.
- **Highlight variabel** di URL dan tabel: hijau jika ada nilainya, merah jika belum ada; arahkan kursor untuk melihat nilainya (nilai secret disamarkan), plus pratinjau URL akhir.
- **Tampilan berdampingan**: buka dua request sekaligus dan bandingkan response-nya (status, header, body JSON per path atau per baris; opsi bandingkan struktur saja).
- **Status bar** (environment aktif, status/waktu/ukuran/test request terakhir, request yang sedang berjalan, provider AI) dan **notifikasi desktop** saat Runner, skenario, atau request lama selesai ketika jendela tidak aktif.
- **Dokumentasi HTML otomatis**: export koleksi menjadi satu file HTML siap dibagikan (daftar endpoint, parameter, body, contoh cURL, contoh response, skenario, pencarian). Nilai rahasia disamarkan. Juga lewat CLI: `ringan export <sumber> -t html`.
- **Template koleksi**: CRUD REST, Login → token → endpoint terproteksi, dan smoke test project sendiri, lengkap dengan assertion dan skenario.
- **Tur singkat** saat pertama kali membuka aplikasi (bisa diulang dari Pengaturan).
- **Bahasa tampilan Inggris/Indonesia** di Pengaturan; asisten AI ikut menjawab dalam bahasa yang dipilih.

### Diubah
- Asisten AI hanya menjawab sesuai konteks request/koleksi yang sedang dibuka (request, response, test, variabel) dan tidak mengarang data yang tidak ada. Pertanyaan di luar konteks tidak diproses: jawaban dihentikan seketika dan pertanyaan itu tidak ikut dikirim di percakapan berikutnya.

### Diperbaiki
- Menu klik kanan pada tab bisa error jika salah satu item menu tidak tersedia.

## [1.1.1] - 2026-11-26

### Diperbaiki
- Aplikasi macOS tidak bisa dibuka setelah diinstal (di Apple Silicon muncul pesan "rusak/damaged"). Aplikasi kini ditandatangani ad-hoc sehingga bisa dibuka lewat klik kanan → Open atau System Settings → Privacy & Security → Open Anyway.

### Ditambahkan
- Link unduhan installer di README dan di catatan GitHub Release, beserta panduan membuka aplikasi di macOS pertama kali.
- Build CI memverifikasi tanda tangan aplikasi macOS dan menjalankannya sebelum dirilis.

## [1.1.0] - 2026-11-26

### Ditambahkan
- Notifikasi saat ada versi baru di GitHub Releases, lengkap dengan catatan perubahannya dan tombol unduh installer yang sesuai sistem operasi (Windows installer/portable, macOS Intel/Apple Silicon).
- Riwayat perubahan per versi (menu **Riwayat perubahan** di sidebar dan Pengaturan), termasuk versi baru yang belum terpasang.
- Halaman "Yang baru" yang muncul sekali setelah aplikasi diperbarui.
- Opsi di Pengaturan untuk mematikan pengecekan update otomatis.
- Workflow rilis: push tag `v*` membangun installer Windows & macOS lalu membuat GitHub Release dengan catatan dari changelog ini.

### Diperbaiki
- Sidebar, response, editor request, history, dan modal tidak bisa di-scroll saat isinya panjang.

### Diubah
- Tampilan responsif: di bawah 1100px panel request/response bertumpuk; di bawah 820px sidebar menjadi drawer (tombol ☰) dan modal, menu, serta tabel menyesuaikan layar.

## [1.0.0] - 2026-11-26

Rilis pertama.

### Ditambahkan
- Editor request: method, URL, query & path params, headers, body (JSON, Text, XML, Form URL-Encoded, Multipart dengan file), auth (Bearer, Basic, API Key, inherit dari folder/koleksi).
- Environment per koleksi, variabel koleksi/request/runtime, variabel dinamis (`{{$guid}}`, `{{$timestamp}}`, dll.), nilai secret.
- Testing: assertion deklaratif, tests JavaScript gaya Chai (`test`, `expect`) plus kompatibilitas `pm.*` Postman, script pre-request & post-response di sandbox tanpa akses jaringan.
- Runner koleksi/folder dengan ringkasan, jeda, berhenti saat gagal, dan `bru.setNextRequest()`.
- Tab request, history request, response viewer (JSON pretty + filter, headers, timeline).
- Import: koleksi Bruno (.bru / JSON), Postman v2.x, OpenAPI 3 / Swagger (JSON & YAML), cURL, dari link GitHub/Gist/raw URL.
- Export: Postman Collection v2.1, OpenAPI 3 (JSON/YAML), Bruno JSON.
- Simpan koleksi sebagai folder `.bru` (Git-friendly) dengan sinkronisasi dua arah.
- Validasi response terhadap schema OpenAPI.
- Live sync dengan project API yang sedang dikembangkan: koleksi ikut ter-update saat spec OpenAPI berubah tanpa menghapus test/script Anda.
- Asisten AI multi-provider (Claude, OpenAI, Gemini, Ollama, OpenRouter, Groq, DeepSeek, OpenAI-compatible) dengan streaming jawaban, pembuatan test & data uji, dan penyamaran data sensitif.
- CLI runner (`ringan run`, `ringan export`) dengan laporan JUnit/HTML/JSON untuk CI.
- Aplikasi desktop Electron untuk Windows dan macOS; API key AI dienkripsi dengan keychain OS.

[Unreleased]: https://github.com/awahids/ringan-api/compare/v1.4.1...HEAD
[1.4.1]: https://github.com/awahids/ringan-api/compare/v1.4.0...v1.4.1
[1.4.0]: https://github.com/awahids/ringan-api/compare/v1.3.0...v1.4.0
[1.3.0]: https://github.com/awahids/ringan-api/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/awahids/ringan-api/compare/v1.1.1...v1.2.0
[1.1.1]: https://github.com/awahids/ringan-api/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/awahids/ringan-api/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/awahids/ringan-api/releases/tag/v1.0.0
