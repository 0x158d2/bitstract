// common.js - utilitas bersama untuk semua halaman BitStract.
// Semua teks dari server dimasukkan lewat textContent / node teks,
// tidak pernah lewat innerHTML, supaya konten pengguna tidak bisa menyisipkan HTML.

export const $ = (sel, root = document) => root.querySelector(sel);
export const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));

export function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attrs || {})) {
    if (value === null || value === undefined || value === false) continue;
    if (key === 'class') node.className = value;
    else if (key === 'dataset') Object.assign(node.dataset, value);
    else if (key === 'on') {
      for (const [evt, fn] of Object.entries(value)) node.addEventListener(evt, fn);
    } else if (key in node && key !== 'list' && key !== 'form') {
      node[key] = value;
    } else {
      node.setAttribute(key, value === true ? '' : String(value));
    }
  }
  appendChildren(node, children);
  return node;
}

export function appendChildren(node, children) {
  for (const child of children.flat(Infinity)) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
}

export class ApiError extends Error {
  constructor(message, status, data) {
    super(message);
    this.status = status;
    this.data = data;
  }
}

export async function api(path, { method = 'GET', body, raw = false } = {}) {
  const opts = { method, credentials: 'same-origin', headers: {} };
  if (body !== undefined) {
    if (body instanceof Uint8Array || body instanceof ArrayBuffer || body instanceof Blob) {
      opts.body = body;
      opts.headers['content-type'] = 'application/octet-stream';
    } else {
      opts.headers['content-type'] = 'application/json';
      opts.body = JSON.stringify(body);
    }
  }
  const res = await fetch(path, opts);
  if (raw) {
    if (!res.ok) throw new ApiError(`HTTP ${res.status}`, res.status);
    return res;
  }
  const text = await res.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = text;
  }
  if (!res.ok) {
    const message = (data && data.error) || `Permintaan gagal (HTTP ${res.status})`;
    throw new ApiError(message, res.status, data);
  }
  return data;
}

// --- format ---------------------------------------------------------------

const dateFmt = new Intl.DateTimeFormat('id-ID', { day: 'numeric', month: 'long', year: 'numeric' });
const dateShortFmt = new Intl.DateTimeFormat('id-ID', { day: 'numeric', month: 'short', year: 'numeric' });
const timeFmt = new Intl.DateTimeFormat('id-ID', { hour: '2-digit', minute: '2-digit' });
const weekdayFmt = new Intl.DateTimeFormat('id-ID', { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' });

export const fmtDate = (ts) => (ts ? dateFmt.format(new Date(ts * 1000)) : '-');
export const fmtDateShort = (ts) => (ts ? dateShortFmt.format(new Date(ts * 1000)) : '-');
export const fmtTime = (ts) => (ts ? timeFmt.format(new Date(ts * 1000)).replace('.', ':') : '-');
export const fmtDateTime = (ts) => (ts ? `${fmtDateShort(ts)}, ${fmtTime(ts)}` : '-');
export const fmtToday = () => weekdayFmt.format(new Date());

export function shortCid(cid, head = 10, tail = 6) {
  if (!cid) return '';
  return cid.length <= head + tail + 1 ? cid : `${cid.slice(0, head)}…${cid.slice(-tail)}`;
}

export function safeUrl(url) {
  if (typeof url !== 'string') return null;
  const trimmed = url.trim();
  if (/^https?:\/\//i.test(trimmed) || trimmed.startsWith('/')) return trimmed;
  return null;
}

// --- UI kecil ---------------------------------------------------------------

let toastTimer = null;
/**
 * Keluar total: hapus sesi Internet Identity yang tersimpan di browser (IndexedDB)
 * supaya tidak "nyangkut" waktu mau masuk lagi, cabut sesi server, lalu ke beranda.
 */
export async function logout() {
  try {
    const mod = await import('/assets/vendor/icp-auth-client.js');
    const client = await mod.AuthClient.create();
    await client.logout();
  } catch {
    // Kalau SDK gagal dimuat, tetap lanjut logout sisi server.
  }
  try {
    await api('/api/auth/logout', { method: 'POST' });
  } catch {
    // abaikan; tetap bersihkan sesi lokal
  }
  try {
    // Sapu sisa data Internet Identity di localStorage juga (kalau ada versi lama).
    for (const key of Object.keys(localStorage)) {
      if (/identity|ic-|ii_|delegation/i.test(key)) localStorage.removeItem(key);
    }
  } catch {
    // localStorage bisa diblokir; abaikan
  }
  location.href = '/';
}

export function toast(message, kind = 'info') {
  let node = $('.toast');
  if (!node) {
    node = el('div', { class: 'toast', role: 'status' });
    document.body.append(node);
  }
  node.textContent = message;
  node.className = `toast ${kind === 'err' ? 'err' : ''} show`;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => node.classList.remove('show'), 3400);
}

export async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    toast('CID disalin ke papan klip');
  } catch {
    const area = el('textarea', { value: text });
    document.body.append(area);
    area.select();
    try {
      document.execCommand('copy');
      toast('CID disalin');
    } catch {
      toast('Gagal menyalin', 'err');
    }
    area.remove();
  }
}

export function cidChip(cid, label) {
  return el(
    'button',
    {
      class: 'cid-chip',
      type: 'button',
      title: `Salin CID: ${cid}`,
      on: { click: () => copyText(cid) },
    },
    label || shortCid(cid),
  );
}

export function trustTag(score) {
  const n = Math.max(0, Number(score) || 0);
  const cls = n > 0 ? 'trust-tag trust-tag--neg' : 'trust-tag trust-tag--pos';
  return el(
    'span',
    {
      class: cls,
      title:
        'Jumlah temuan inkonsistensi penulis — 0 = belum ada temuan (hijau), +1 setiap kali AI menemukan pertentangan dengan artikel sebelumnya',
    },
    `inkonsistensi ${n}`,
  );
}

/**
 * Tanda inkonsistensi khusus satu versi berita (bukan total milik penulis).
 * Hanya versi yang ditandai inkonsisten oleh AI yang mendapat "inkonsistensi 1";
 * versi lain menampilkan "inkonsistensi 0" hijau (atau netral kalau belum diperiksa).
 */
export function articleTag(item) {
  const inconsistent = Boolean(item && item.inconsistent);
  const checked = Boolean(item && item.ai_checked);
  if (inconsistent) {
    return el(
      'span',
      {
        class: 'trust-tag trust-tag--neg',
        title: 'AI menemukan pertentangan antara versi berita ini dengan artikel sebelumnya',
      },
      'inkonsistensi 1',
    );
  }
  return el(
    'span',
    {
      class: 'trust-tag trust-tag--pos',
      title: checked
        ? 'AI: versi berita ini konsisten dengan artikel sebelumnya'
        : 'Belum ada temuan inkonsistensi (belum diperiksa AI)',
    },
    'inkonsistensi 0',
  );
}

export function statusBadge(status) {
  const text = { published: 'terbit', draft: 'draf', archived: 'arsip' }[status] || status;
  return el('span', { class: `badge badge--${status}` }, text);
}

// --- Masthead bersama -------------------------------------------------------

export async function initSite({ active = '' } = {}) {
  const [config, stats, me] = await Promise.all([
    api('/api/config').catch(() => ({ site_name: 'BitStract', features: {} })),
    api('/api/stats').catch(() => null),
    api('/api/auth/me').then((r) => r.user).catch(() => null),
  ]);

  const header = document.getElementById('masthead');
  if (header) header.replaceChildren(...mastheadNodes({ config, stats, me, active }));
  ensureLayananModal();

  const footerHost = document.getElementById('site-footer');
  if (footerHost) footerHost.replaceChildren(...footerNodes(config));
  else {
    const footer = el('footer', { class: 'site-footer', id: 'site-footer' }, ...footerNodes(config));
    document.body.append(footer);
  }

  // Bilah navigasi bawah khusus layar kecil.
  const tabbar = buildTabBar({ me, active });
  const oldBar = $('.tabbar');
  if (oldBar) oldBar.replaceWith(tabbar);
  else document.body.append(tabbar);

  // Laci kategori khusus layar kecil (dibuka tombol garis-3 di baris nav).
  const oldBackdrop = $('.drawer-backdrop');
  if (oldBackdrop) oldBackdrop.remove();
  const oldPanel = $('#rubrik-drawer');
  if (oldPanel) oldPanel.remove();
  document.body.append(...drawerNodes({ config, active, me }));
  document.addEventListener('keydown', (ev) => {
    if (ev.key === 'Escape') closeDrawer();
  });

  return { config, stats, me };
}

// --- Popup "Layanan": mengambang di halaman yang sama (id="layanan") ----------

function openLayanan() {
  const modal = document.getElementById('layanan');
  if (!modal) return;
  modal.hidden = false;
  document.body.classList.add('layanan-open');
}

function closeLayanan() {
  const modal = document.getElementById('layanan');
  if (!modal) return;
  modal.hidden = true;
  document.body.classList.remove('layanan-open');
}

// Daftar layanan di popup "Layanan". Tambah layanan baru cukup di sini.
const LAYANAN_LIST = [
  {
    title: 'BitStract Token AI',
    desc: 'Token API AI untuk aplikasi atau proyekmu. Beli langsung di bitstract.my.id.',
    href: 'https://bitstract.my.id/',
    cta: 'Beli token di bitstract.my.id ↗',
  },
];

function ensureLayananModal() {
  if (document.getElementById('layanan')) return;

  const modal = el(
    'div',
    {
      id: 'layanan',
      class: 'layanan-pop',
      role: 'dialog',
      'aria-modal': 'true',
      'aria-labelledby': 'layanan-title',
      hidden: true,
      on: {
        click: (ev) => {
          if (ev.target === modal) closeLayanan();
        },
      },
    },
    el(
      'div',
      { class: 'layanan-pop__card' },
      el(
        'button',
        { type: 'button', class: 'layanan-pop__close', 'aria-label': 'Tutup layanan', on: { click: () => closeLayanan() } },
        '×',
      ),
      el('div', { class: 'kicker kicker--mark' }, 'Layanan'),
      el('h2', { class: 'layanan-pop__title', id: 'layanan-title' }, 'Layanan BitStract'),
      el(
        'ul',
        { class: 'layanan-list' },
        ...LAYANAN_LIST.map((item) =>
          el(
            'li',
            { class: 'layanan-item' },
            el('h3', {}, item.title),
            item.desc ? el('p', {}, item.desc) : null,
            el(
              'a',
              {
                class: 'btn btn--primary btn--sm',
                href: item.href,
                target: '_blank',
                rel: 'noopener noreferrer',
              },
              item.cta,
            ),
          ),
        ),
      ),
      el('p', { class: 'note', style: 'margin:.5rem 0 0' }, 'Layanan lain segera menyusul.'),
    ),
  );
  document.body.append(modal);

  document.addEventListener('click', (ev) => {
    const trigger = ev.target && ev.target.closest ? ev.target.closest('.js-layanan') : null;
    if (trigger) {
      ev.preventDefault();
      openLayanan();
    }
  });
  document.addEventListener('keydown', (ev) => {
    if (ev.key === 'Escape') closeLayanan();
  });
}

function buildTabBar({ me, active }) {
  const NS = 'http://www.w3.org/2000/svg';
  const icon = (d) => {
    const svg = document.createElementNS(NS, 'svg');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('width', '19');
    svg.setAttribute('height', '19');
    svg.setAttribute('fill', 'none');
    svg.setAttribute('stroke', 'currentColor');
    svg.setAttribute('stroke-width', '1.5');
    svg.setAttribute('stroke-linecap', 'round');
    svg.setAttribute('stroke-linejoin', 'round');
    svg.setAttribute('aria-hidden', 'true');
    const path = document.createElementNS(NS, 'path');
    path.setAttribute('d', d);
    svg.append(path);
    return svg;
  };

  const tab = (href, label, d, on) =>
    el(
      'a',
      { class: on ? 'tab tab--on' : 'tab', href, 'aria-current': on ? 'page' : null },
      icon(d),
      el('span', {}, label),
    );

  const account = me
    ? tab('/dashboard', 'Meja', 'M4 20v-2a4 4 0 0 1 4-4h8a4 4 0 0 1 4 4v2M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z', active === 'dashboard')
    : tab('/masuk', 'Masuk', 'M15 3h4a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1h-4M10 17l5-5-5-5M15 12H3', active === 'masuk' || active === 'daftar');

  return el(
    'nav',
    { class: 'tabbar', 'aria-label': 'Navigasi utama' },
    tab('/', 'Beranda', 'M3 11.5 12 4l9 7.5M5 10v9a1 1 0 0 0 1 1h4v-6h4v6h4a1 1 0 0 0 1-1v-9', active === 'beranda' || active.startsWith('rubrik:')),
    tab('/verifikasi', 'Verifikasi', 'M12 3 4 6v6c0 5 3.5 8 8 9 4.5-1 8-4 8-9V6l-8-3ZM9 12l2 2 4-4', active === 'verifikasi'),
    tab('/dashboard?new=1', 'Tulis', 'M4 20h4l10-10-4-4L4 16v4ZM14 6l4 4', false),
    account,
  );
}

function mastheadNodes({ config, stats, me, active }) {
  const fixedSections = Array.isArray(config && config.sections) && config.sections.length
    ? config.sections
    : ['AI', 'Ekonomi', 'Crypto', 'Umum'];
  const topSections = fixedSections.slice(0, 6);

  const strip = el(
    'div',
    { class: 'masthead__strip wrap' },
    el('span', {}, el('strong', {}, fmtToday())),
    el(
      'div',
      { class: 'masthead__links' },
      el('a', { href: '#layanan', class: 'masthead__layanan js-layanan' }, 'Layanan'),
      el('a', { href: '/verifikasi', class: 'masthead__verify' }, 'Verifikasi publik →'),
    ),
  );

  const brand = el(
    'div',
    { class: 'masthead__brand wrap' },
    el(
      'a',
      { class: 'masthead__logo', href: '/' },
      el('img', { class: 'masthead__mark', src: '/assets/img/logo-bitstract.png', alt: '', width: 204, height: 192 }),
      el('span', {}, config.site_name || 'BitStract'),
    ),
    el('p', { class: 'masthead__tagline' }, 'Jurnalisme yang bisa diperiksa siapa pun'),
    el(
      'p',
      { class: 'masthead__meta' },
      stats
        ? `${stats.articles} berita · ${stats.revisions} revisi · ${stats.users} akun`
        : 'arsip terverifikasi',
    ),
  );

  const links = [
    el('a', { href: '/', 'aria-current': active === 'beranda' ? 'page' : null }, 'Beranda'),
    ...topSections.map((name) =>
      el(
        'a',
        {
          href: `/?kategori=${encodeURIComponent(name)}`,
          'aria-current': active === `rubrik:${name}` ? 'page' : null,
        },
        name,
      ),
    ),
    el('a', { href: '/verifikasi', 'aria-current': active === 'verifikasi' ? 'page' : null }, 'Verifikasi'),
    el('a', { href: '/download/apk', download: '', title: 'Unduh aplikasi Android (APK)' }, 'Download'),
  ];

  const right = me
    ? [
        el('a', { href: '/dashboard', 'aria-current': active === 'dashboard' ? 'page' : null }, 'Meja Redaksi'),
        el('span', { class: 'muted' }, `@${me.handle}`),
        el(
          'a',
          {
            href: '#',
            on: {
              click: async (ev) => {
                ev.preventDefault();
                await logout();
              },
            },
          },
          'Keluar',
        ),
      ]
    : [el('a', { class: 'nav__cta', href: '/masuk', 'aria-current': active === 'masuk' ? 'page' : null }, 'Masuk')];

  const nav = el(
    'nav',
    { class: 'nav wrap', 'aria-label': 'Navigasi utama' },
    el('div', { class: 'nav__links' }, ...links),
    // Tampilan HP: "Beranda" di kiri, tombol garis-3 di kanan membuka laci kategori.
    el('a', { class: 'nav__home', href: '/' }, 'Beranda'),
    el(
      'button',
      {
        class: 'nav__toggle',
        type: 'button',
        'aria-expanded': 'false',
        'aria-controls': 'rubrik-drawer',
        'aria-label': 'Buka daftar kategori',
        on: { click: () => toggleDrawer() },
      },
      barsIcon(),
    ),
    el('div', { class: 'nav__right' }, ...right),
  );

  return [strip, brand, nav];
}

function barsIcon() {
  const NS = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('width', '22');
  svg.setAttribute('height', '22');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '1.6');
  svg.setAttribute('stroke-linecap', 'round');
  for (const y of [7, 12, 17]) {
    const line = document.createElementNS(NS, 'line');
    line.setAttribute('x1', '4');
    line.setAttribute('x2', '20');
    line.setAttribute('y1', String(y));
    line.setAttribute('y2', String(y));
    svg.append(line);
  }
  return svg;
}

function drawerNodes({ config, active, me }) {
  const sections =
    Array.isArray(config && config.sections) && config.sections.length
      ? config.sections
      : ['AI', 'Ekonomi', 'Crypto', 'Umum'];

  const backdrop = el('div', { class: 'drawer-backdrop', on: { click: () => closeDrawer() } });
  const panel = el(
    'aside',
    { class: 'drawer', id: 'rubrik-drawer', 'aria-label': 'Daftar kategori' },
    el(
      'div',
      { class: 'drawer__head' },
      el('span', { class: 'kicker' }, 'Kategori'),
      el(
        'button',
        { class: 'drawer__close', type: 'button', 'aria-label': 'Tutup daftar kategori', on: { click: () => closeDrawer() } },
        '×',
      ),
    ),
    el(
      'ul',
      { class: 'drawer__list' },
      el('li', {}, el('a', { href: '/', class: active === 'beranda' ? 'on' : null }, 'Beranda')),
      ...sections.map((name) =>
        el(
          'li',
          {},
          el(
            'a',
            { href: `/?kategori=${encodeURIComponent(name)}`, class: active === `rubrik:${name}` ? 'on' : null },
            name,
          ),
        ),
      ),
    ),
    el(
      'div',
      { class: 'drawer__foot' },
      me
        ? el(
            'button',
            {
              class: 'drawer__logout',
              type: 'button',
              on: {
                click: async () => {
                  closeDrawer();
                  await logout();
                },
              },
            },
            `Keluar (@${me.handle})`,
          )
        : null,
      el(
        'a',
        { href: '/download/apk', download: '', class: 'drawer__download' },
        'Download APK (Android)',
      ),
      el('span', { class: 'note' }, 'Langsung unduh, tanpa Play Store'),
    ),
  );
  return [backdrop, panel];
}

function openDrawer() {
  document.body.classList.add('drawer-open');
  const btn = $('.nav__toggle');
  if (btn) btn.setAttribute('aria-expanded', 'true');
}

function closeDrawer() {
  document.body.classList.remove('drawer-open');
  const btn = $('.nav__toggle');
  if (btn) btn.setAttribute('aria-expanded', 'false');
}

function toggleDrawer() {
  if (document.body.classList.contains('drawer-open')) closeDrawer();
  else openDrawer();
}

function footerNodes(config) {
  return [
    el(
      'div',
      { class: 'wrap footer-grid' },
      el(
        'div',
        {},
        el('strong', {}, config.site_name || 'BitStract'),
        ' — berita yang bisa diperiksa siapa pun.',
      ),
      el(
        'div',
        {},
        el('a', { href: '/verifikasi' }, 'Verifikasi'),
        ' · ',
        el('a', { href: '/dashboard' }, 'Meja Redaksi'),
        ' · ',
        el('a', { href: '/download/apk', download: '' }, 'Download APK'),
        ' · ',
        el('a', { href: '#layanan', class: 'js-layanan' }, 'Layanan API'),
      ),
    ),
  ];
}

export function renderBlocks(container, blocks) {
  container.replaceChildren();
  const list = Array.isArray(blocks) ? blocks : [];
  if (!list.length) {
    container.append(el('p', { class: 'empty' }, 'Isi berita kosong.'));
    return;
  }

  for (const block of list) {
    const kind = (block && block.k) || 'p';
    const text = typeof block.x === 'string' ? block.x : '';

    if (kind === 'h2') container.append(el('h2', {}, text));
    else if (kind === 'h3') container.append(el('h3', {}, text));
    else if (kind === 'hr') container.append(el('hr'));
    else if (kind === 'code') container.append(el('pre', {}, el('code', {}, text)));
    else if (kind === 'quote') {
      const q = el('blockquote', {}, text);
      if (block.by) q.append(el('cite', {}, block.by));
      container.append(q);
    } else if (kind === 'list') {
      const items = Array.isArray(block.items)
        ? block.items
        : text
            .split('\n')
            .map((s) => s.trim())
            .filter(Boolean);
      container.append(el('ul', {}, ...items.map((item) => el('li', {}, item))));
    } else if (kind === 'img') {
      const src = safeUrl(block.src);
      if (!src) continue;
      const fig = el('figure', {}, el('img', { src, alt: block.cap || '', loading: 'lazy', decoding: 'async' }));
      if (block.cap) fig.append(el('figcaption', {}, block.cap));
      container.append(fig);
    } else {
      container.append(el('p', {}, text));
    }
  }
}

// --- Halaman detail verifikasi (dipakai berita & verifikasi) -----------------

function humanCheck(name) {
  const map = {
    'keutuhan-blok': 'Isi tidak diubah',
    'tanda-tangan': 'Ditandatangani penulis',
    'rantai-revisi': 'Riwayat utuh',
    indeks: 'Daftar berita',
    'berkas-car': 'Berkas bukti valid',
  };
  return map[name] || name;
}

export function renderVerifyReport(host, report, opts = {}) {
  const { showChain = true, showVerdict = true } = opts;
  host.replaceChildren();

  const verdict = el(
    'div',
    { class: `verify-verdict ${report.ok ? 'ok' : 'bad'}` },
    report.ok ? 'Terverifikasi' : 'Belum terverifikasi',
  );

  const checks = el(
    'ul',
    { class: 'checks' },
    ...(report.checks || []).map((c) =>
      el(
        'li',
        {},
        el('span', { class: `tag ${c.ok ? 'ok' : 'bad'}` }, c.ok ? 'OK' : 'GAGAL'),
        el('span', { class: 'name' }, humanCheck(c.name)),
        el('span', { class: 'detail' }, c.detail),
      ),
    ),
  );

  const left = el('div', {}, el('div', { class: 'field__label' }, 'Hasil pemeriksaan'), checks);

  const fields = el('div', {});
  const addField = (label, value, mono = true) => {
    fields.append(
      el(
        'div',
        { class: 'field' },
        el('div', { class: 'field__label' }, label),
        el('div', { class: 'field__value', style: mono ? null : 'font-family:var(--serif);font-size:1rem' }, value || '—'),
      ),
    );
  };

  addField('Kode bukti (CID)', report.root);
  if (report.signature) {
    addField('Tanda tangan digital', `${report.signature.alg} · ${report.signature.ok ? 'cocok' : 'tidak cocok'}`);
    addField('Sidik penulis', report.signature.fingerprint);
  }
  addField('Ukuran data', `${report.blocks} bagian · ${report.block_bytes} byte`);

  // Detail teknis dilipat supaya panel tetap ringkas, terutama di layar HP.
  if (report.signature) {
    fields.append(
      el(
        'details',
        { class: 'tech' },
        el('summary', {}, 'Info lainnya'),
        el(
          'div',
          { class: 'field' },
          el('div', { class: 'field__label' }, 'Kunci publik'),
          el('div', { class: 'field__value' }, report.signature.pubkey),
        ),
        el(
          'div',
          { class: 'field' },
          el('div', { class: 'field__label' }, 'SHA-256 payload ditandatangani'),
          el('div', { class: 'field__value' }, report.signature.signed_payload_sha256),
        ),
      ),
    );
  }

  const right = el('div', {}, fields);

  if (showVerdict) host.append(verdict);
  host.append(el('div', { class: 'verify-grid' }, left, right));

  if (report.errors && report.errors.length) {
    host.append(
      el(
        'div',
        { class: 'alert alert--err' },
        ...report.errors.map((e, i) => el('div', {}, `${i + 1}. ${e}`)),
      ),
    );
  }

  if (showChain && report.chain && report.chain.length) {
    host.append(
      el('div', { class: 'field__label', style: 'margin-top:1rem' }, 'Riwayat versi (versi 1 → terbaru)'),
      el(
        'ul',
        { class: 'history-list' },
        ...report.chain.map((step) =>
          el(
            'li',
            {},
            el('span', { class: 'rev' }, `versi ${step.rev}`),
            el('span', {}, step.cid),
            el('span', { class: step.sig_ok ? 'tag ok' : 'tag bad', style: 'font-family:var(--mono);font-size:.62rem' }, step.sig_ok ? 'sig ok' : 'sig bad'),
          ),
        ),
      ),
    );
  }
}

// PWA: daftarkan service worker supaya situs bisa di-"Install app" di HP/desktop
// dan tetap terbuka saat koneksi lambat. Hanya di konteks aman (HTTPS/localhost).
if (typeof navigator !== 'undefined' && 'serviceWorker' in navigator && window.isSecureContext) {
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('/sw.js').catch(() => {});
  });
}
