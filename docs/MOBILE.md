# BitStract di HP: PWA, APK, dan hosting

BitStract adalah **situs web** (server Rust + halaman HTML/CSS/JS). Supaya bisa
dipakai seperti aplikasi di HP, ada tiga tingkatan — dari yang paling cepat:

| Cara | Hasil | Perlu apa | Cocok untuk |
|---|---|---|---|
| **PWA** (sudah aktif) | Ikon di layar utama, buka tanpa address bar, tetap terbuka saat offline | Situs di-host lewat **HTTPS** | Semua orang, tanpa Play Store |
| **APK (Capacitor)** | Berkas `.apk` yang bisa dibagikan/di-install | Situs online + workflow `Build APK Android` (sudah ada) | Bagikan APK langsung / uji di HP |
| **TWA / AAB signing** | Rilis Play Store | Akun Play Console + keystore | Publikasi resmi di Play Store |

## 1. PWA — tanpa membangun apa pun

Situs sudah membawa `web/manifest.webmanifest`, ikon 192/512 (+ maskable),
dan service worker `web/sw.js` (cangkang aplikasi di-cache; data API selalu
dari jaringan).

1. Host BitStract di alamat **HTTPS** (lihat bagian Hosting di bawah).
2. Buka di Chrome Android → menu ⋮ → **Install app / Tambah ke layar utama**.
3. Ikon BitStract muncul di layar utama; membukanya tampil layar penuh.

Service worker hanya aktif di `https://` atau `localhost` — di IP biasa tidak.

## 2. APK — lewat GitHub Actions (tanpa Android Studio)

Workflow `.github/workflows/android-apk.yml` membangun APK debug memakai
[Capacitor](https://capacitorjs.com) (`mobile/`).

1. Pastikan situs BitStract sudah online di HTTPS, mis. `https://bitstract.example.com`.
2. Di GitHub → tab **Actions** → **Build APK Android** → **Run workflow** →
   isi `app_url` dengan URL situs → Run.
3. Setelah selesai, unduh **Artifacts → bitstract-debug-apk** → `app-debug.apk`.
4. Pindahkan ke HP, izinkan "install dari sumber tidak dikenal", pasang.

APK ini adalah **WebView** yang memuat situs dari `app_url` (diset di
`mobile/capacitor.config.json` → `server.url`). Jadi setiap update situs
langsung terlihat di APK tanpa build ulang.

### Build APK di komputer sendiri

```powershell
cd mobile
npm install
# ganti server.url di capacitor.config.json ke URL situsmu
npx cap add android
npx cap sync android
npx cap open android     # butuh Android Studio; atau: cd android; .\gradlew assembleDebug
```

APK debug ada di `mobile/android/app/build/outputs/apk/debug/app-debug.apk`.

### Catatan penting untuk APK

- **Login Internet Identity**: jendela login II terbuka sebagai popup ke
  `identity.ic0.app`. Di WebView Android biasanya berfungsi; bila di perangkat
  tertentu popup diblokir, tambahkan plugin `@capacitor/browser` dan buka URL
  login lewat browser sistem.
- **Versi rilis / Play Store** butuh keystore sendiri
  (`./gradlew assembleRelease` atau `bundleRelease`) — jangan pakai debug APK
  untuk publikasi. Untuk Play Store, unggah **AAB** dan daftarkan
  [Digital Asset Links] bila memakai TWA.
- **IPFS di HP**: tombol "Lihat data di IPFS ↗" membuka `/ipfs/{cid}` di server
  BitStract; tidak perlu aplikasi IPFS di HP.

## 3. Hosting yang paling cocok untuk APK/PWA

APK/PWA cukup membuka **satu URL HTTPS**. Paling sederhana dan andal: jalankan
**seluruh BitStract di satu server** (halaman + API + IPFS sekaligus):

- **VPS / Render / Railway / Fly / Koyeb** dengan `Dockerfile` repo ini
  (`PORT` diisi otomatis, data di volume `/data`), lalu pasang domain + HTTPS
  (Caddy/Nginx atau bawaan platform).
- **Netlify** tetap bisa dipakai sebagai lapisan depan: `netlify.toml` menyajikan
  `web/` dan memproxy `/api/*` + `/ipfs/*` ke backend Rust (`GANTI-DENGAN-URL-BACKEND`).

Alternatif lain:

- **Hybrid ICP**: UI (`web/`) di asset canister ICP, API tetap di server Rust —
  butuh CORS + sesi Bearer lintas-domain, jadi tidak diperlukan untuk APK.
- **Port penuh ke canister ICP**: bukan hal kecil — SQLite → stable memory,
  blockstore → stable memory, Kubo/IPFS → HTTP outcall. Bukan jalur yang
  disarankan untuk sekarang.
