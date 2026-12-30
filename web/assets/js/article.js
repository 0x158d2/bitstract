// article.js - halaman baca berita + panel verifikasi publik.

import {
  $,
  el,
  api,
  initSite,
  fmtDate,
  fmtDateTime,
  shortCid,
  cidChip,
  copyText,
  trustTag,
  renderBlocks,
  renderVerifyReport,
  statusBadge,
  shortCid as short,
  toast,
} from './common.js';

const slug = decodeURIComponent(location.pathname.split('/')[2] || '').replace(/\/+$/, '');
const revParam = new URLSearchParams(location.search).get('rev');
const root = $('#article-root');

// Garis kemajuan baca 2px di tepi atas (khusus halaman berita).
const readingProgress = el('div', { class: 'reading-progress', 'aria-hidden': 'true' });
document.body.append(readingProgress);
const updateProgress = () => {
  const doc = document.documentElement;
  const max = doc.scrollHeight - doc.clientHeight;
  readingProgress.style.transform = `scaleX(${max > 0 ? Math.min(1, Math.max(0, doc.scrollTop / max)) : 0})`;
};
window.addEventListener('scroll', updateProgress, { passive: true });
window.addEventListener('resize', updateProgress);
updateProgress();

const site = await initSite({ active: 'beranda' });

if (!slug) {
  root.replaceChildren(el('div', { class: 'alert alert--err' }, 'Slug berita tidak ada di URL.'));
} else {
  try {
    const data = await api(`/api/articles/${encodeURIComponent(slug)}`);
    let article = data.article;
    let viewingRev = null;
    let report = data.verify;

    if (revParam && revParam !== data.article.cid) {
      const revData = await api(
        `/api/articles/${encodeURIComponent(slug)}/revisions/${encodeURIComponent(revParam)}`,
      );
      article = revData.article;
      viewingRev = revData.revision;
      // Laporan verifikasi harus untuk revisi yang sedang dibaca, bukan kepala terbaru.
      report = await api(`/api/verify/${encodeURIComponent(revParam)}`).catch(() => data.verify);
    }

    document.title = `${article.title} — ${site.config.site_name || 'BitStract'}`;
    render(article, data, viewingRev, report);
  } catch (err) {
    root.replaceChildren(
      el('div', { class: 'alert alert--err' }, `Berita tidak bisa dimuat: ${err.message}`),
      el('div', { class: 'btn-row' }, el('a', { class: 'btn', href: '/' }, '← Beranda')),
    );
  }
}

function render(article, data, viewingRev, report) {
  const meta = data.meta;
  const isHead = !viewingRev;
  const nodes = [];

  if (viewingRev) {
    nodes.push(
      el(
        'div',
        { class: 'rev-banner' },
        `Anda membaca versi ${viewingRev.seq} (${fmtDateTime(viewingRev.created_at)}), bukan versi terbaru. `,
        el('a', { href: `/berita/${slug}` }, 'Lihat versi terbaru →'),
      ),
    );
  }

  if (meta.status !== 'published') {
    nodes.push(
      el(
        'div',
        { class: 'rev-banner' },
        `Status berita: ${meta.status} — hanya terlihat oleh penulis/admin.`,
      ),
    );
  }

  if (data.needs_publish) {
    nodes.push(
      el(
        'div',
        { class: 'rev-banner' },
        'Ada perubahan yang belum diterbitkan. Buka Meja Redaksi lalu tekan Terbitkan.',
      ),
    );
  }

  // Kepala artikel
  nodes.push(
    el(
      'header',
      { class: 'article__head' },
      el(
        'div',
        { class: 'kicker kicker--mark' },
        el('a', { href: `/?kategori=${encodeURIComponent(article.section)}`, style: 'text-decoration:none' }, article.section || 'Umum'),
        ' · ',
        `versi ${article.rev}`,
      ),
      el('h1', { class: 'article__title' }, article.title),
      article.dek ? el('p', { class: 'article__dek' }, article.dek) : null,
      el(
        'div',
        { class: 'byline' },
        el('a', { href: `/penulis/${encodeURIComponent(article.author.handle)}`, style: 'text-decoration:none' }, el('strong', {}, article.author.name)),
        el('span', {}, `@${article.author.handle}`),
        trustTag(meta.author ? meta.author.trust_score : 0),
        el('span', {}, '·'),
        el('span', {}, fmtDate(article.created)),
        el('span', {}, '·'),
        el('span', {}, `± ${readingMinutes(article.body)} menit baca`),
        article.sig_ok && report.ok
          ? el('span', { class: 'stamp', title: 'Tanda tangan Ed25519 sah · rantai revisi utuh' }, 'terverifikasi')
          : null,
      ),
    ),
  );

  // Badan
  const bodyEl = el('div', { class: 'article-body' });
  renderBlocks(bodyEl, article.body);
  nodes.push(bodyEl);

  if (article.tags && article.tags.length) {
    nodes.push(
      el(
        'div',
        { class: 'byline', style: 'margin-top:2rem;padding-top:.75rem;border-top:1px solid var(--rule)' },
        ...article.tags.map((tag) => el('span', {}, `#${tag}`)),
      ),
    );
  }

  // Panel verifikasi — ringkas untuk pembaca umum; detail teknis dilipat di "Lihat bukti".
  const currentCid = article.cid;
  const histByCid = new Map((data.history || []).map((rev) => [rev.cid, rev]));
  const reportHost = el('div', { id: 'verify-report' });
  const chainHost = el('div', {});

  const drawReport = (rep) => {
    renderVerifyReport(reportHost, { ...rep, root: currentCid, checks: rep.checks || [] }, { showChain: false });
    chainHost.replaceChildren(...historyNodes(rep, histByCid, meta, currentCid));
  };

  const okNow = Boolean(report.ok);
  const actions = el(
    'div',
    { class: 'btn-row', style: 'margin:.6rem 0 0' },
    el(
      'button',
      {
        class: 'btn btn--sm',
        type: 'button',
        on: {
          click: async () => {
            try {
              const fresh = await api(`/api/verify/${encodeURIComponent(currentCid)}`);
              drawReport(fresh);
              toast(fresh.ok ? 'Hasil: terverifikasi' : 'Hasil: belum terverifikasi', fresh.ok ? 'info' : 'err');
            } catch (err) {
              toast(err.message, 'err');
            }
          },
        },
      },
      'Periksa ulang',
    ),
    el('a', { class: 'btn btn--sm btn--ghost', href: `/api/articles/${encodeURIComponent(slug)}/car`, download: '' }, 'Unduh bukti (.car)'),
    el('button', { class: 'btn btn--sm btn--ghost', type: 'button', on: { click: () => copyText(currentCid) } }, 'Salin kode bukti'),
    el('a', { class: 'btn btn--sm btn--ghost', href: `/verifikasi?cid=${encodeURIComponent(currentCid)}` }, 'Buka di halaman verifikasi'),
  );

  if (site.me && (site.me.role === 'admin' || site.me.handle === article.author.handle)) {
    actions.append(el('a', { class: 'btn btn--sm btn--ghost', href: `/dashboard?edit=${encodeURIComponent(slug)}` }, 'Ubah berita'));
  }

  const panel = el(
    'section',
    { class: 'verify-panel', id: 'verifikasi', 'aria-label': 'Verifikasi' },
    el(
      'div',
      { class: 'verify-simple' },
      el('div', { class: `verify-verdict ${okNow ? 'ok' : 'bad'}` }, okNow ? 'Terverifikasi' : 'Belum terverifikasi'),
      el(
        'p',
        { class: 'note', style: 'margin:0' },
        okNow
          ? `Ditulis oleh ${article.author.name} (@${article.author.handle}). Isi berita ini utuh dan tidak diubah sejak diterbitkan.`
          : 'Bukti keaslian berita ini belum bisa diperiksa saat ini.',
      ),
      actions,
    ),
    el(
      'details',
      { class: 'tech', style: 'margin-top:.6rem' },
      el('summary', {}, 'Lihat bukti & riwayat perubahan'),
      reportHost,
      chainHost,
      el(
        'p',
        { class: 'note', style: 'margin:.5rem 0 0' },
        'Kode bukti (CID) adalah sidik digital berita ini — siapa pun bisa memeriksanya lewat halaman Verifikasi atau berkas .car, tanpa perlu percaya pada server.',
      ),
      el(
        'div',
        { class: 'btn-row', style: 'margin-top:.5rem' },
        el(
          'a',
          {
            class: 'btn btn--sm btn--ghost',
            href: `${(site.config.ipfs_gateway || 'https://dweb.link').replace(/\/+$/, '')}/ipfs/${currentCid}`,
            target: '_blank',
            rel: 'noopener noreferrer',
          },
          'Buka di IPFS ↗',
        ),
        el('a', { class: 'btn btn--sm btn--ghost', href: `/verifikasi?cid=${encodeURIComponent(currentCid)}` }, 'Graf bukti'),
      ),
    ),
  );
  drawReport(report);
  nodes.push(panel);

  // Baca berikutnya: 2 berita lain dari rubrik yang sama
  const nextHost = el('section', { class: 'next-read', hidden: true, 'aria-label': 'Baca berikutnya' });
  nodes.push(nextHost);
  loadNextRead(nextHost, article);

  // Navigasi bawah
  nodes.push(
    el(
      'div',
      { class: 'btn-row', style: 'margin-top:1.5rem' },
      el('a', { class: 'btn btn--ghost', href: '/' }, '← Semua berita'),
      el('a', { class: 'btn btn--ghost', href: '/verifikasi' }, 'Verifikasi berkas lain'),
    ),
  );

  root.replaceChildren(...nodes);
}

/** Perkiraan waktu baca dari jumlah kata seluruh blok (200 kata/menit). */
function readingMinutes(blocks) {
  let words = 0;
  for (const block of blocks || []) {
    const parts = [block.x, block.by, block.cap, ...(Array.isArray(block.items) ? block.items : [])];
    for (const part of parts) {
      if (typeof part === 'string') words += part.trim().split(/\s+/).filter(Boolean).length;
    }
  }
  return Math.max(1, Math.round(words / 200));
}

/** Isi kotak "Baca berikutnya" dengan berita lain dari rubrik yang sama. */
async function loadNextRead(host, article) {
  try {
    const data = await api(`/api/articles?limit=6&section=${encodeURIComponent(article.section)}`);
    const items = (data.items || []).filter((it) => it.slug !== slug).slice(0, 2);
    if (!items.length) return;
    host.hidden = false;
    host.replaceChildren(
      el('h2', { class: 'next-read__title' }, 'Baca berikutnya'),
      el(
        'div',
        { class: 'next-read__grid' },
        ...items.map((it) =>
          el(
            'article',
            { class: 'next-read__item' },
            el(
              'div',
              { class: 'byline' },
              el('span', { class: 'kicker' }, it.section || 'Umum'),
              trustTag(it.author ? it.author.trust_score : 0),
            ),
            el('h3', {}, el('a', { href: `/berita/${it.slug}` }, it.title)),
            it.dek ? el('p', {}, it.dek) : '',
          ),
        ),
      ),
    );
  } catch {
    /* kotak opsional: abaikan bila gagal */
  }
}

/**
 * Daftar riwayat revisi tunggal untuk panel verifikasi.
 * Urutan dan status tanda tangan berasal dari rantai DAG laporan verifikasi;
 * tanggal & ukuran diambil dari indeks database bila ada entrinya.
 */
function historyNodes(rep, histByCid, meta, currentCid) {
  const steps = rep.chain || [];
  if (!steps.length) return [];

  const list = el(
    'ul',
    { class: 'history-list', style: 'margin-top:.6rem' },
    ...steps.map((step) => {
      const hist = histByCid.get(step.cid);
      const notes = [step.cid === meta.head_cid ? 'kepala' : null, step.cid === currentCid ? 'sedang dilihat' : null]
        .filter(Boolean)
        .join(' · ');

      return el(
        'li',
        {},
        el('span', { class: 'rev' }, `versi ${step.rev}`),
        el(
          'a',
          { href: `/berita/${slug}?rev=${encodeURIComponent(step.cid)}` },
          shortCid(step.cid, 16, 8),
          notes ? `  (${notes})` : '',
        ),
        el(
          'span',
          { class: 'muted', style: 'display:flex;gap:.45rem;align-items:center;justify-content:flex-end;flex-wrap:wrap' },
          hist ? `${fmtDateTime(hist.created_at)} · ${Math.max(1, Math.round(hist.size / 1024))} KB` : '',
          el('span', { class: `tag ${step.sig_ok ? 'tag--ok' : 'tag--high'}` }, step.sig_ok ? 'sig ok' : 'sig bad'),
        ),
      );
    }),
  );

  return [
    el('div', { class: 'field__label', style: 'margin-top:1.25rem' }, 'Riwayat perubahan (terbaru → awal)'),
    list,
  ];
}
