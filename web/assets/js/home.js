// home.js - beranda, halaman rubrik, dan halaman penulis.

import {
  $,
  el,
  api,
  initSite,
  fmtDate,
  fmtTime,
  cidChip,
  trustTag,
  shortCid,
  toast,
} from './common.js';

const params = new URLSearchParams(location.search);
const rubrik = params.get('kategori') || params.get('rubrik') || '';
const kueri = params.get('q') || '';
const penulis = location.pathname.startsWith('/penulis/')
  ? decodeURIComponent(location.pathname.split('/')[2] || '').replace(/\/+$/, '')
  : params.get('penulis') || '';

const active = rubrik ? `rubrik:${rubrik}` : 'beranda';
const site = await initSite({ active });

// Judul & header bagian ------------------------------------------------
let heading = null;
if (penulis) {
  heading = `Tulisan @${penulis}`;
  document.title = `${heading} — ${site.config.site_name || 'BitStract'}`;
} else if (rubrik) {
  heading = `Kategori ${rubrik}`;
  document.title = `${heading} — ${site.config.site_name || 'BitStract'}`;
} else if (kueri) {
  heading = `Hasil pencarian “${kueri}”`;
  document.title = `${heading} — ${site.config.site_name || 'BitStract'}`;
}

const main = $('#front-main');
const rail = $('#front-rail');

// Ambil berita ---------------------------------------------------------
const query = new URLSearchParams({ limit: '30' });
if (rubrik) query.set('section', rubrik);
if (penulis) query.set('penulis', penulis);
if (kueri) query.set('q', kueri);

let items = [];
try {
  const data = await api(`/api/articles?${query.toString()}`);
  items = data.items || [];
} catch (err) {
  main.replaceChildren(el('div', { class: 'alert alert--err' }, `Gagal memuat berita: ${err.message}`));
  toast('Gagal memuat berita', 'err');
}

// Profil penulis (sidik kunci + jumlah inkonsistensi) untuk halaman /penulis/:handle
let profile = null;
if (penulis) {
  try {
    profile = await api(`/api/penulis/${encodeURIComponent(penulis)}`);
  } catch {
    profile = null;
  }
}
const profileMeta = profile ? ` · ${profile.fingerprint} · inkonsistensi ${profile.trust_score}` : '';

// Render ---------------------------------------------------------------
if (!items.length) {
  main.replaceChildren(
    topSearch(),
    heading ? el('div', { class: 'list-head' }, el('h2', {}, heading)) : '',
    el(
      'div',
      { class: 'empty' },
      penulis
        ? `Belum ada berita terbit dari @${penulis}.`
        : kueri
          ? 'Tidak ada berita yang cocok dengan pencarian itu.'
          : 'Belum ada berita terbit. Masuk ke Meja Redaksi untuk menulis yang pertama.',
    ),
    el(
      'div',
      { class: 'btn-row' },
      el('a', { class: 'btn btn--primary', href: '/dashboard' }, 'Buka Meja Redaksi'),
      el('a', { class: 'btn btn--ghost', href: '/verifikasi' }, 'Halaman verifikasi'),
    ),
  );
} else {
  const nodes = [];
  if (heading) {
    nodes.push(
      el(
        'div',
        { class: 'list-head' },
        el('h2', {}, heading),
        el('span', { class: 'kicker' }, `${items.length} berita${profileMeta}`),
      ),
    );
  }

  if (!kueri && !penulis && !rubrik) {
    nodes.push(leadStory(items[0]));
    if (items.length > 1) {
      nodes.push(el('div', { class: 'secondary' }, ...items.slice(1, 3).map(storyCard)));
    }
    const rest = items.slice(3);
    if (rest.length) {
      nodes.push(
        el(
          'div',
          { class: 'list-head' },
          el('h2', {}, 'Terbaru'),
          el('span', { class: 'kicker' }, 'urut waktu terbit'),
        ),
        el('ol', { class: 'chrono' }, ...rest.map((item, i) => chronoRow(item, i, true))),
      );
    }
  } else {
    nodes.push(el('ol', { class: 'chrono', style: 'margin-top:1rem' }, ...items.map((item, i) => chronoRow(item, i, true))));
  }

  main.replaceChildren(topSearch(), ...nodes);
}

/** Di HP formulir pencarian tampil di atas daftar berita; di desktop pindah ke rail kanan. */
function topSearch() {
  return el('div', { class: 'search-top' }, searchForm());
}

function searchForm() {
  return el(
    'form',
    {
      on: {
        submit: (ev) => {
          ev.preventDefault();
          const value = ev.target.q.value.trim();
          location.href = value ? `/?q=${encodeURIComponent(value)}` : '/';
        },
      },
    },
    el('input', { class: 'input', type: 'search', name: 'q', value: kueri, placeholder: 'Cari judul atau dek…', 'aria-label': 'Cari berita' }),
  );
}

// --- komponen kartu ----------------------------------------------------

function byline(item) {
  return el(
    'div',
    { class: 'byline' },
    el('strong', {}, item.author.name),
    el('span', {}, `@${item.author.handle}`),
    trustTag(item.author.trust_score),
    el('span', {}, '·'),
    el('span', {}, fmtDate(item.published_at || item.updated_at)),
  );
}

function leadStory(item) {
  return el(
    'article',
    { class: 'lead' },
    el('div', { class: 'kicker kicker--mark' }, item.section || 'Umum'),
    el(
      'h1',
      { class: 'lead__title' },
      el('a', { href: `/berita/${item.slug}` }, item.title),
    ),
    item.dek ? el('p', { class: 'lead__dek' }, item.dek) : null,
    el(
      'div',
      { class: 'byline' },
      el('strong', {}, item.author.name),
      el('span', {}, `@${item.author.handle}`),
      trustTag(item.author.trust_score),
      el('span', {}, '·'),
      el('span', {}, fmtDate(item.published_at || item.updated_at)),
      el('span', {}, '·'),
      el('span', {}, `versi ${item.rev}`),
    ),
  );
}

function storyCard(item) {
  return el(
    'article',
    { class: 'story' },
    el('div', { class: 'kicker' }, item.section || 'Umum'),
    el('h2', { class: 'story__title' }, el('a', { href: `/berita/${item.slug}` }, item.title)),
    item.dek ? el('p', { class: 'story__dek' }, item.dek) : null,
    byline(item),
  );
}

function chronoRow(item, index = 0, withThumb = false) {
  const thumb =
    withThumb && item.image
      ? el(
          'a',
          { class: 'chrono__thumb', href: `/berita/${item.slug}`, tabindex: '-1', 'aria-hidden': 'true' },
          el('img', { src: item.image, alt: '', loading: 'lazy' }),
        )
      : null;
  const text = el(
    'div',
    { class: 'chrono__text' },
    el('h3', { class: 'chrono__title' }, el('a', { href: `/berita/${item.slug}` }, item.title)),
    el(
      'div',
      { class: 'byline' },
      el('span', {}, `${item.section || 'Umum'}`),
      el('span', {}, '·'),
      el('span', {}, item.author.name),
      trustTag(item.author.trust_score),
      el('span', {}, '·'),
      el('span', {}, fmtDate(item.published_at || item.updated_at)),
      cidChip(item.head_cid),
    ),
  );
  const no = el('span', { class: 'chrono__no', 'aria-hidden': 'true' }, String(index + 1).padStart(2, '0'));
  const time = el(
    'time',
    { datetime: new Date((item.published_at || item.updated_at) * 1000).toISOString() },
    fmtTime(item.published_at || item.updated_at),
  );
  const mainCol = el('div', { class: 'chrono__main' }, thumb, text);
  return withThumb
    ? el('li', { class: 'chrono__row--thumb' }, no, mainCol, time)
    : el('li', {}, no, time, mainCol);
}

// --- rail ---------------------------------------------------------------

function renderRail() {
  const nodes = [];

  // Pencarian (di HP blok ini disembunyikan; formulir yang sama tampil di atas daftar berita)
  nodes.push(el('div', { class: 'rail-block rail-block--search' }, el('h2', {}, 'Cari arsip'), searchForm()));

  nodes.push(
    el(
      'div',
      { class: 'rail-block rail-block--howto', style: 'border-bottom:0' },
      el('h2', {}, 'Tentang'),
      el(
        'p',
        { class: 'note', style: 'margin:0 0 .75rem' },
        'Setiap berita ditandatangani penulisnya dan tidak bisa diubah diam-diam. Buka “Lihat bukti & riwayat perubahan” di bawah berita untuk memeriksa keasliannya.',
      ),
      el('a', { class: 'btn btn--ghost btn--sm', href: '/verifikasi' }, 'Cara kerja verifikasi'),
    ),
  );

  rail.replaceChildren(...nodes);
}

renderRail();
