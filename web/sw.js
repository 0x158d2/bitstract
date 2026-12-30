// Service worker BitStract: cangkang aplikasi (HTML/CSS/JS/ikon) disimpan agar
// aplikasi tetap terbuka saat jaringan lambat/putus. Data berita & API selalu
// diambil langsung dari jaringan (tidak pernah di-cache), jadi isi selalu segar.

const CACHE = 'bitstract-v1';

// Halaman/aset yang membentuk cangkang aplikasi.
const SHELL = [
  '/',
  '/index.html',
  '/berita.html',
  '/verifikasi.html',
  '/dashboard.html',
  '/masuk.html',
  '/atur-username.html',
  '/assets/css/bitstract.css',
  '/assets/js/common.js',
  '/assets/js/home.js',
  '/assets/js/article.js',
  '/assets/js/verify.js',
  '/assets/js/dag.js',
  '/assets/js/editor.js',
  '/assets/js/auth.js',
  '/assets/js/username.js',
  '/assets/vendor/icp-auth-client.js',
  '/assets/img/logo-bitstract.png',
  '/assets/img/favicon.png',
  '/assets/img/icon-192.png',
  '/assets/img/icon-512.png',
  '/assets/img/icon-maskable-512.png',
  '/assets/img/apple-touch-icon.png',
  '/manifest.webmanifest',
];

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE).then((cache) => cache.addAll(SHELL)).then(() => self.skipWaiting()),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

// Halaman yang punya berkas HTML masing-masing (untuk fallback offline saat
// membuka rute seperti /berita/<slug> tanpa jaringan).
function shellForPath(pathname) {
  if (pathname.startsWith('/berita') || pathname === '/berita.html') return '/berita.html';
  if (pathname === '/verifikasi' || pathname === '/verifikasi.html') return '/verifikasi.html';
  if (pathname === '/dashboard' || pathname === '/dashboard.html') return '/dashboard.html';
  if (pathname === '/masuk' || pathname === '/masuk.html') return '/masuk.html';
  if (pathname === '/atur-username' || pathname === '/atur-username.html') return '/atur-username.html';
  return '/index.html';
}

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;

  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return; // font/eksternal: biarkan browser
  if (url.pathname.startsWith('/api/') || url.pathname.startsWith('/ipfs/')) return; // data: selalu jaringan

  // Navigasi halaman: network-first, fallback ke cangkang HTML yang di-cache.
  if (req.mode === 'navigate') {
    event.respondWith(
      fetch(req)
        .then((res) => {
          if (res && res.ok) {
            const copy = res.clone();
            caches.open(CACHE).then((cache) => cache.put(req, copy)).catch(() => {});
          }
          return res;
        })
        .catch(async () => {
          const cache = await caches.open(CACHE);
          return (
            (await cache.match(req, { ignoreSearch: true })) ||
            (await cache.match(shellForPath(url.pathname))) ||
            new Response('Offline — BitStract butuh koneksi untuk memuat berita.', {
              status: 503,
              headers: { 'content-type': 'text/plain; charset=utf-8' },
            })
          );
        }),
    );
    return;
  }

  // Aset statis: cache-first, lalu perbarui di latar (stale-while-revalidate).
  event.respondWith(
    caches.open(CACHE).then(async (cache) => {
      const cached = await cache.match(req, { ignoreSearch: true });
      const network = fetch(req)
        .then((res) => {
          if (res && res.ok) cache.put(req, res.clone()).catch(() => {});
          return res;
        })
        .catch(() => null);
      if (cached) return cached;
      const res = await network;
      return res || new Response('', { status: 504 });
    }),
  );
});
