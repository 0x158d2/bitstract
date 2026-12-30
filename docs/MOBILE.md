# BitStract di HP: PWA, APK, dan hosting

BitStract itu situs web (server Rust plus halaman HTML/CSS/JS). Biar bisa dipakai
kayak aplikasi di HP, ada tiga cara, dari yang paling gampang:

| Cara | Hasil | Perlu apa | Cocok buat |
|---|---|---|---|
| PWA (sudah aktif) | Ikon di layar utama, kebuka tanpa address bar, tetap kebuka walau offline | Situs di-host lewat HTTPS | Semua orang, nggak perlu Play Store |
| APK (Capacitor) | Berkas `.apk` yang bisa dibagi atau di-install | Situs online plus workflow Build APK Android (sudah ada) | Bagi-bagi APK langsung atau tes di HP |
| TWA / AAB signing | Rilis Play Store | Akun Play Console dan keystore | Publikasi resmi di Play Store |

## 1. PWA, tanpa build apa pun

Situsnya sudah ada `web/manifest.webmanifest`, ikon 192/512 plus maskable, dan
service worker `web/sw.js`. Cangkang aplikasinya di-cache, sedangkan data API
selalu diambil dari jaringan.

1. Host BitStract di alamat HTTPS (lihat bagian hosting di bawah).
2. Buka di Chrome Android, menu titik tiga, lalu Install app atau Tambah ke layar utama.
3. Ikon BitStract muncul di layar utama. Dibuka, tampilnya layar penuh.

Service worker cuma aktif di `https://` atau `localhost`, jadi di IP biasa nggak jalan.

## 2. APK lewat GitHub Actions (nggak perlu Android Studio)

Workflow `.github/workflows/android-apk.yml` bikin APK debug pakai
[Capacitor](https://capacitorjs.com) (foldernya di `mobile/`).

1. Pastikan situs BitStract sudah online di HTTPS, misalnya `https://bitstract.example.com`.
2. Di GitHub, buka tab Actions, pilih Build APK Android, klik Run workflow,
   isi `app_url` dengan URL situsmu, lalu Run.
3. Setelah selesai, unduh Artifacts, `bitstract-debug-apk`, lalu ambil `app-debug.apk`.
4. Pindahkan ke HP, izinkan install dari sumber nggak dikenal, pasang.

APK ini isinya WebView yang memuat situs dari `app_url` (diset di
`mobile/capacitor.config.json`, field `server.url`). Jadi tiap update situs
langsung kelihatan di APK tanpa build ulang.

### Build APK sendiri di komputer

```powershell
cd mobile
npm install
# ganti server.url di capacitor.config.json ke URL situsmu
npx cap add android
npx cap sync android
npx cap open android     # butuh Android Studio, atau: cd android; .\gradlew assembleDebug
```

APK debug-nya ada di `mobile/android/app/build/outputs/apk/debug/app-debug.apk`.

### Catatan penting buat APK

- Login Internet Identity: jendela loginnya kebuka sebagai popup ke
  `identity.ic0.app`. Di WebView Android biasanya jalan. Kalau di perangkat
  tertentu popup-nya diblokir, tambahkan plugin `@capacitor/browser` dan buka
  login lewat browser sistem.
- Kalau mau rilis atau masuk Play Store, perlu keystore sendiri
  (`./gradlew assembleRelease` atau `bundleRelease`). Jangan pakai APK debug
  buat publikasi. Buat Play Store, unggah AAB, dan daftarkan Digital Asset Links
  kalau pakai TWA.
- IPFS di HP: tombol "Lihat data di IPFS" membuka `/ipfs/{cid}` di server
  BitStract, jadi nggak perlu aplikasi IPFS di HP.

## 3. Hosting yang paling cocok buat APK dan PWA

APK dan PWA cuma butuh satu URL HTTPS. Paling gampang dan andal: jalanin seluruh
BitStract di satu server (halaman, API, dan IPFS sekaligus).

- VPS, Render, Railway, Fly, atau Koyeb pakai `Dockerfile` di repo ini
  (`PORT` diisi otomatis, data di volume `/data`). Setelah itu pasang domain dan
  HTTPS (Caddy, Nginx, atau bawaan platform).
- Netlify tetap bisa dipakai sebagai lapisan depan. `netlify.toml` menyajikan
  folder `web/` dan memproxy `/api/*` plus `/ipfs/*` ke backend Rust
  (`GANTI-DENGAN-URL-BACKEND`).

Alternatif lain:

- Hybrid ICP: UI (`web/`) di asset canister ICP, API tetap di server Rust. Ini
  butuh CORS dan sesi Bearer lintas-domain, jadi nggak perlu buat APK.
- Port penuh ke canister ICP: bukan pekerjaan kecil. SQLite pindah ke stable
  memory, blockstore pindah ke stable memory, Kubo/IPFS diganti HTTP outcall.
  Bukan jalur yang disarankan buat sekarang.
