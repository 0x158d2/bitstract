# Keputusan desain UI - "broadsheet, bukan template AI"

Tujuan: situs berita yang terasa seperti terbitan cetak editorial, bukan landing page SaaS.
Aturan yang dipegang:

- **Kertas & tinta.** Palet dibatasi 1 warna kertas (`#f7f4ec`), 1 tinta (`#16130f`),
  1 aksen oxblood (`#9e2b1f`) yang dipakai sangat hemat (kutipan, garis aktif, fokus).
  Mode gelap mengikuti `prefers-color-scheme` dengan kertas `#14120f`.
- **Tanpa gradien, tanpa bayangan, tanpa glassmorphism, tanpa emoji, tanpa kartu
  bersudut bulat besar.** Radius maksimum 2px; pemisah memakai garis rambut 1px.
- **Tipografi sebagai struktur.** Judul & isi memakai serif variable *Newsreader*
  (dengan fallback Georgia/Iowan), label/angka/CID memakai *IBM Plex Mono*. Sans
  hanya untuk kontrol & UI. Skala memakai `clamp()` supaya judul ikut membesar di layar lebar.
- **Hierarki ala surat kabar.** Masthead: strip edisi (tanggal, angka arsip, tautan verifikasi)
  → nama terbitan besar di antara dua garis → tagline miring → nav mono huruf kapital.
  Beranda: 1 berita utama, 2 berita pendukung, sisanya daftar kronologis, plus rel kanan
  berisi arsip, CID indeks terakhir, kronik bit, dan penjelasan cara verifikasi.
- **Drop cap** pada paragraf pertama badan berita; kutipan memakai garis aksen kiri.
- **Bukti jadi bagian dari tampilan.** Panel "Verifikasi publik" di bawah setiap berita
  menampilkan pemeriksaan (OK/GAGAL), fingerprint kunci, CID, riwayat revisi bertaut,
  tombol unduh `.car`, dan tautan gateway IPFS.
- **Editor blok** (Meja Redaksi) memakai tata letak dua kolom: formulir lebar di kiri,
  rel metadata lengket (status, CID kepala, fingerprint, tombol) di kanan; jenis blok
  terlihat sebagai label mono, urutan bisa digeser dengan ↑/↓ tanpa drag.
- **Aksesibilitas.** Fokus terlihat (`outline 2px` aksen), konten dinamis memakai
  `aria-live`, semua teks pengguna dimasukkan lewat `textContent`/node teks (tidak ada
  `innerHTML` dengan data server), tombol punya label aksesibel, mode cetak untuk artikel.

## Referensi yang ditelaah

- TryGhost/Editorial - <https://github.com/tryGhost/editorial> : tata letak editorial
  dengan fokus konten; diambil semangat *masthead kuat + ruang baca lapang*.
- sawyerpollard/Frost - <https://github.com/sawyerpollard/Frost> : tema surat kabar
  berbasis Casper; referensi struktur halaman indeks/artikel/tag.
- TryGhost/Casper - <https://github.com/tryghost/casper> : disiplin tipografi artikel
  (ukuran judul, dek, byline) yang jadi pembanding ukuran body 66ch.
- geoffmcnamara/newspaper-hugo-subtheme - <https://github.com/geoffmcnamara/newspaper-hugo-subtheme> :
  contoh klasik nuansa koran cetak (kutipan Silke Voigts / CodePen `jldif`).
- Newsly "The Broadsheet" - <https://ghost-theme.com/documentation/newsly/> : pembanding
  bagaimana tema berita modern menata hero + seksi berbasis rubrik.

Yang **tidak** diambil dari referensi: font eksternal berbayar, ikon vektor bertumpuk,
animasi hero, grid kartu bergaya marketplace, atau komponen UI ala dashboard SaaS.

## Tampilan HP (< 40rem)

- **Bilah navigasi bawah** (Beranda · Verifikasi · Tulis · Masuk/Meja) menggantikan baris sesi di
  nav; nav atas menjadi satu baris rubrik yang bisa digeser horizontal, tanpa wrap.
- Tabel Meja Redaksi berubah menjadi daftar kartu (header tabel disembunyikan), form editor satu
  kolom, teks judul/body disesuaikan ukurannya, padding bawah tubuh memberi ruang bilah bawah.
- **Teks duplikat dipangkas**: angka arsip hanya di strip masthead (blok “Arsip” di rail dihapus),
  blok “Cara memeriksa” disembunyikan di HP, ringkasan graf hanya muncul di toolbar, legenda
  verifikasi jadi satu baris, dan kunci publik/payload verifikasi dilipat ke `Detail teknis`.
- **Aksen baru**: garis kemajuan baca 2px di tepi atas halaman berita, cap miring
  `TERVERIFIKASI` di samping byline, kotak aksen kecil di depan kicker, nomor urut kronologis
  (`01, 02, …`) di daftar Terbaru, dan tombol file input yang diselaraskan dengan gaya mono.
- Semua aset dilayani dengan `Cache-Control: no-cache` sehingga perubahan UI langsung terpakai.
- **Nav HP**: baris nav hanya berisi “Beranda” di kiri + tombol garis-3 di kanan yang membuka
  **laci rubrik** (geser dari kanan, ada backdrop, tutup lewat ×/backdrop/Esc). Tautan
  “Verifikasi publik →” di strip atas disembunyikan di HP karena sudah ada di bilah bawah.
- **Pencarian di atas berita** untuk HP: formulir yang sama dengan rail ditampilkan di atas daftar
  (`search-top`), blok “Cari arsip” di rail disembunyikan di HP.

## Ritme bacaan (anti-bosan)

- Paragraf pertama (lede) 1.14em + drop cap; estimasi “± N menit baca” di byline (200 kata/menit).
- Kotak **Baca berikutnya** di bawah artikel: 2 berita lain dari rubrik yang sama.
- Editor: peringatan halus bila ada ≥5 blok paragraf berturut-turut, dan tombol **”** pada blok
  paragraf untuk mengubahnya jadi kutipan (pull-quote) - mendorong variasi visual tanpa memblokir.

## Berkas

```
web/assets/css/bitstract.css   sistem desain tunggal (token, masthead, beranda, artikel,
                               panel verifikasi, dashboard, editor, verifikasi, cetak)
web/assets/js/common.js        DOM helper (el), api(), format tanggal id-ID, masthead,
                               render blok badan berita, render laporan verifikasi
web/assets/js/home.js          beranda / rubrik / penulis
web/assets/js/article.js       halaman baca + panel verifikasi + riwayat
web/assets/js/editor.js        Meja Redaksi (daftar tulisan, editor blok, terbit, pengguna)
web/assets/js/verify.js        halaman verifikasi (CID atau unggah .car)
web/assets/js/auth.js          masuk / daftar
```

Tidak ada langkah build: buka `web/` langsung dari server Rust (`BITSTRACT_WEB_DIR`).
