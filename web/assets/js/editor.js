// editor.js - Meja Redaksi: daftar tulisan, editor blok, penerbitan, kelola pengguna.

import {
  $,
  $$,
  el,
  api,
  initSite,
  fmtDateTime,
  fmtDateShort,
  shortCid,
  statusBadge,
  toast,
  copyText,
  logout,
} from './common.js';

const site = await initSite({ active: 'dashboard' });
const main = $('#desk-main');
const navButtons = $$('.desk__nav button');

// Dideklarasikan sebelum boot() dipanggil: openEditor() memakai KINDS secara sinkron.
const KINDS = [
  ['p', 'Paragraf'],
  ['h2', 'Subjudul'],
  ['h3', 'Judul kecil'],
  ['quote', 'Kutipan'],
  ['list', 'Daftar'],
  ['img', 'Gambar'],
  ['code', 'Kode'],
  ['hr', 'Garis'],
];

const state = {
  view: 'articles',
  me: site.me,
  editing: null, // { slug, rev, cid, status, title } atau null untuk tulisan baru
  blocks: [],
  dirty: false,
};

if (!site.me) {
  location.replace(`/masuk?next=${encodeURIComponent('/dashboard' + location.search)}`);
} else {
  // Dipanggil setelah `state` terinisialisasi (boot memakai state secara sinkron).
  boot();
}

async function boot() {
  // Wajib isi username dulu sebelum memakai fitur Tulisan saya / Tulis baru / Token API.
  if (site.me.needs_username) {
    location.replace(`/atur-username?next=${encodeURIComponent('/dashboard')}`);
    return;
  }
  if (site.me.role === 'admin') {
    $('#nav-users').hidden = false;
    $('#nav-settings').hidden = false;
  }
  navButtons.forEach((btn) => btn.addEventListener('click', () => navigate(btn.dataset.view)));
  const logoutBtn = $('#nav-logout');
  if (logoutBtn) logoutBtn.addEventListener('click', () => logout());

  const params = new URLSearchParams(location.search);
  const editParam = params.get('edit');
  if (editParam) {
    await openEditor(editParam);
  } else if (params.get('new') === '1') {
    // Dipakai bilah navigasi bawah HP: "Tulis" -> langsung buka editor kosong.
    await openEditor(null);
  } else {
    await showArticles();
  }
}

function setNav(view) {
  navButtons.forEach((btn) => {
    if (btn.dataset.view === view) btn.setAttribute('aria-current', 'true');
    else btn.removeAttribute('aria-current');
  });
}

async function navigate(view) {
  if (view === 'editor') return openEditor(null);
  if (view === 'users') return showUsers();
  if (view === 'settings') return showSettings();
  if (view === 'tokens') return showTokens();
  return showArticles();
}

// ---------------------------------------------------------------------------
// Daftar tulisan
// ---------------------------------------------------------------------------

async function showArticles() {
  state.view = 'articles';
  state.editing = null;
  setNav('articles');
  main.replaceChildren(el('h1', { class: 'desk__title' }, 'Tulisan saya'), el('p', { class: 'desk__sub' }, 'Memuat…'));

  let items = [];
  try {
    const data = await api('/api/articles?mine=1&status=all&limit=100');
    items = data.items || [];
  } catch (err) {
    main.replaceChildren(el('div', { class: 'alert alert--err' }, err.message));
    return;
  }

  const rows = items.map((item) =>
    el(
      'tr',
      {},
      el(
        'td',
        { class: 'title-cell' },
        el('a', { href: `/berita/${item.slug}`, target: '_blank', rel: 'noopener' }, item.title),
        el('div', { class: 'note' }, `${item.section} · /${item.slug}`),
      ),
      el('td', {}, statusBadge(item.status)),
      el('td', { class: 'mono', style: 'font-size:.72rem' }, `versi ${item.rev}`),
      el('td', { class: 'mono', style: 'font-size:.72rem' }, fmtDateShort(item.updated_at)),
      el('td', { class: 'mono', style: 'font-size:.68rem' }, shortCid(item.head_cid, 10, 6)),
      el(
        'td',
        {},
        el(
          'div',
          { class: 'btn-row', style: 'margin:0' },
          el('button', { class: 'btn btn--sm', type: 'button', on: { click: () => openEditor(item.slug) } }, 'Ubah'),
          item.status !== 'published'
            ? el('button', { class: 'btn btn--sm btn--primary', type: 'button', on: { click: () => publishFromList(item.slug) } }, 'Terbitkan')
            : null,
          item.status !== 'archived'
            ? el('button', { class: 'btn btn--sm btn--ghost', type: 'button', on: { click: () => archive(item.slug) } }, 'Arsipkan')
            : null,
          site.me && site.me.role === 'admin'
            ? el('button', { class: 'btn btn--sm btn--ghost', type: 'button', title: 'Hapus permanen dari server', on: { click: () => purgeArticle(item.slug, item.title) } }, 'Hapus')
            : null,
        ),
      ),
    ),
  );

  const table = el(
    'table',
    { class: 'table' },
    el(
      'thead',
      {},
      el('tr', {}, ...['Judul', 'Status', 'Revisi', 'Diperbarui', 'CID', 'Aksi'].map((h) => el('th', {}, h))),
    ),
    el('tbody', {}, ...rows),
  );

  main.replaceChildren(
    el(
      'div',
      { style: 'display:flex;justify-content:space-between;align-items:baseline;gap:1rem;flex-wrap:wrap' },
      el('div', {}, el('h1', { class: 'desk__title' }, 'Tulisan saya'), el('p', { class: 'desk__sub' }, `${items.length} tulisan · @${site.me.handle} · peran ${site.me.role} · kunci ${site.me.fingerprint}`)),
      el('button', { class: 'btn btn--primary', type: 'button', on: { click: () => openEditor(null) } }, 'Tulis berita baru'),
    ),
    items.length ? table : el('p', { class: 'empty' }, 'Belum ada tulisan. Mulai dengan “Tulis berita baru”.'),
  );
}

async function publishFromList(slug) {
  // Semua penerbitan lewat editor agar melewati gerbang pra-terbit.
  await openEditor(slug);
  if (state.publishOut && state.editing && state.editing.slug === slug) {
    await openPublishGate(state.publishOut, state.refreshMeta);
  }
}

async function purgeArticle(slug, title) {
  const ok = confirm(
    `Hapus permanen “${title}”?\n\n` +
      'Berita, semua versi, berkas .car, dan blok yang tidak dipakai berita lain akan dibuang dari server ini. ' +
      'Salinan yang sudah tersebar di IPFS publik tidak bisa ditarik.',
  );
  if (!ok) return;
  try {
    const res = await api(`/api/articles/${encodeURIComponent(slug)}?purge=1`, { method: 'DELETE' });
    toast(`Dihapus permanen: ${res.revisions_removed} versi, ${res.blocks_removed} blok, ${res.car_files_removed} berkas CAR`);
    await showArticles();
  } catch (err) {
    toast(err.message, 'err');
  }
}

async function archive(slug) {
  if (!confirm(`Arsipkan “${slug}”? Konten tetap ada di arsip publik, hanya ditarik dari indeks.`)) return;
  try {
    await api(`/api/articles/${encodeURIComponent(slug)}/archive`, { method: 'POST' });
    toast('Berita diarsipkan');
    await showArticles();
  } catch (err) {
    toast(err.message, 'err');
  }
}

// ---------------------------------------------------------------------------
// Editor
// ---------------------------------------------------------------------------

async function openEditor(slug) {
  state.view = 'editor';
  state.editing = null;
  state.blocks = [];
  state.dirty = false;
  setNav('editor');

  let data = null;
  if (slug) {
    main.replaceChildren(el('p', { class: 'empty' }, 'Memuat tulisan…'));
    try {
      data = await api(`/api/articles/${encodeURIComponent(slug)}`);
    } catch (err) {
      main.replaceChildren(el('div', { class: 'alert alert--err' }, err.message));
      return;
    }
  }

  const article = data ? data.article : null;
  const meta = data ? data.meta : null;
  state.editing = article
    ? { slug: article.slug, rev: article.rev, cid: article.cid, status: meta.status, title: article.title }
    : { slug: null, rev: 0, cid: null, status: 'draft', title: '' };

  const blockSource = article && Array.isArray(article.body) ? article.body : [{ k: 'p', x: '' }];
  state.blocks = blockSource.map((b) => ({
    k: b.k || 'p',
    x: typeof b.x === 'string' ? b.x : '',
    by: b.by || '',
    src: b.src || '',
    cap: b.cap || '',
    items: Array.isArray(b.items) ? b.items : [],
  }));

  const titleInput = el('textarea', {
    class: 'textarea textarea--title',
    rows: 2,
    placeholder: 'Judul berita',
    'aria-label': 'Judul',
    value: article ? article.title : '',
    on: { input: (ev) => (state.dirty = true) },
  });
  const dekInput = el('textarea', {
    class: 'textarea',
    rows: 2,
    placeholder: 'Dek — satu-dua kalimat inti berita',
    'aria-label': 'Dek',
    value: article ? article.dek : '',
    on: { input: (ev) => (state.dirty = true) },
  });
  // Kategori adalah daftar tetap dari server (AI, Ekonomi, Crypto, Umum).
  const sections =
    Array.isArray(site.config.sections) && site.config.sections.length
      ? site.config.sections
      : ['AI', 'Ekonomi', 'Crypto', 'Umum'];
  const currentSection = article && sections.includes(article.section) ? article.section : 'Umum';
  const sectionInput = el(
    'select',
    {
      class: 'select',
      'aria-label': 'Kategori',
      on: { change: () => (state.dirty = true) },
    },
    ...sections.map((s) => el('option', { value: s, selected: s === currentSection }, s)),
  );
  const tagsInput = el('input', {
    class: 'input mono',
    type: 'text',
    placeholder: 'politik, apbn, daerah',
    value: article ? (article.tags || []).join(', ') : '',
    on: { input: (ev) => (state.dirty = true) },
  });

  const blocksHost = el('div', { class: 'blocks' });
  const rhythmHint = el(
    'p',
    { class: 'rhythm-hint', hidden: true },
    'Lima paragraf berturut-turut tanpa jeda — selingi subjudul, kutipan, atau gambar supaya tidak monoton.',
  );
  renderBlocksEditor(blocksHost);

  const addBlockRow = el(
    'div',
    { class: 'btn-row' },
    el(
      'select',
      {
        class: 'select',
        style: 'width:auto',
        'aria-label': 'Jenis bagian baru',
        id: 'new-block-kind',
      },
      ...KINDS.map(([value, label]) => el('option', { value }, label)),
    ),
    el(
      'button',
      {
        class: 'btn',
        type: 'button',
        on: {
          click: () => {
            const kind = $('#new-block-kind').value;
            state.blocks.push({ k: kind, x: '', by: '', src: '', cap: '', items: [] });
            state.dirty = true;
            renderBlocksEditor(blocksHost);
            const last = blocksHost.lastElementChild;
            if (last) last.querySelector('textarea, input')?.focus();
          },
        },
      },
      'Tambah bagian',
    ),
  );

  // Rail kanan -----------------------------------------------------------
  const cidValue = el('div', { class: 'field__value' }, state.editing.cid || '— (belum disimpan)');
  const statusValue = el('div', { class: 'field__value' }, state.editing.status);
  const publishOut = el('div', {});
  state.publishOut = publishOut;

  const saveBtn = el(
    'button',
    {
      class: 'btn btn--primary',
      type: 'button',
      on: {
        click: async () => {
          const saved = await saveDraft({ titleInput, dekInput, sectionInput, tagsInput });
          if (saved) refreshMeta();
        },
      },
    },
    'Simpan',
  );

  const publishBtn = el(
    'button',
    {
      class: 'btn',
      type: 'button',
      on: {
        click: async () => {
          // Hanya simpan kalau berita baru atau isinya memang berubah,
          // supaya tidak bikin versi kosong tiap kali tombol Terbitkan ditekan.
          if (!state.editing.slug || state.dirty) {
            const saved = await saveDraft({ titleInput, dekInput, sectionInput, tagsInput });
            if (!saved) return;
          }
          publishBtn.disabled = true;
          try {
            await openPublishGate(publishOut, refreshMeta);
          } finally {
            publishBtn.disabled = false;
          }
        },
      },
    },
    'Terbitkan',
  );

  function refreshMeta() {
    cidValue.textContent = state.editing.cid || '—';
    statusValue.textContent = `Status: ${state.editing.status} · versi ${state.editing.rev}`;
  }
  state.refreshMeta = refreshMeta;

  const rail = el(
    'aside',
    { class: 'editor-rail' },
    el('div', { class: 'field' }, el('div', { class: 'field__label' }, 'Status & versi'), statusValue),
    el('details', { class: 'tech' }, el('summary', {}, 'Info teknis'), el('div', { class: 'field' }, el('div', { class: 'field__label' }, 'Kode berita (CID)'), cidValue), el('div', { class: 'field' }, el('div', { class: 'field__label' }, 'Sidik penulis'), el('div', { class: 'field__value' }, site.me.fingerprint))),
    el(
      'div',
      { class: 'btn-row', style: 'flex-direction:column;align-items:stretch' },
      saveBtn,
      publishBtn,
      state.editing.slug
        ? el('a', { class: 'btn btn--ghost', href: `/berita/${state.editing.slug}`, target: '_blank', rel: 'noopener' }, 'Lihat di situs ↗')
        : null,
      state.editing.slug
        ? el('a', { class: 'btn btn--ghost', href: `/api/articles/${encodeURIComponent(state.editing.slug)}/car`, download: '' }, 'Unduh .car')
        : null,
    ),
    el(
      'p',
      { class: 'note', style: 'margin-top:1rem' },
      'Setiap kali disimpan, dibuat versi baru yang ditandatangani atas nama Anda.',
    ),
    publishOut,
  );

  main.replaceChildren(
    el('h1', { class: 'desk__title' }, article ? 'Ubah berita' : 'Tulis berita baru'),
    el('p', { class: 'desk__sub' }, article ? `${article.slug} · ${article.rev} revisi` : 'Draf tersimpan aman di server'),
    el(
      'div',
      { class: 'editor-grid' },
      el(
        'div',
        {},
        el('div', { class: 'form-row' }, titleInput),
        el('div', { class: 'form-row' }, dekInput),
        el(
          'div',
          { class: 'form-grid' },
          el('div', { class: 'form-row' }, el('label', { class: 'field-label' }, 'Kategori'), sectionInput),
          el('div', { class: 'form-row' }, el('label', { class: 'field-label' }, 'Tag (pisahkan koma)'), tagsInput),
        ),
        el('div', { class: 'field-label', style: 'margin-top:1.25rem' }, 'Isi berita'),
        blocksHost,
        rhythmHint,
        addBlockRow,
      ),
      rail,
    ),
  );
  refreshMeta();
  updateRhythmHint();
}

function renderBlocksEditor(host) {
  host.replaceChildren();
  updateRhythmHint();
  if (!state.blocks.length) {
    host.append(el('p', { class: 'empty' }, 'Belum ada isi.'));
    return;
  }

  state.blocks.forEach((block, index) => {
    const kindSelect = el(
      'select',
      {
        class: 'block__kind',
        'aria-label': `Jenis bagian ${index + 1}`,
        on: {
          change: (ev) => {
            block.k = ev.target.value;
            state.dirty = true;
            renderBlocksEditor(host);
          },
        },
      },
      ...KINDS.map(([value, label]) => el('option', { value, selected: value === block.k }, label)),
    );

    const tools = el(
      'div',
      { class: 'block__tools' },
      kindSelect,
      el(
        'div',
        { class: 'block__order' },
        el(
          'button',
          {
            type: 'button',
            title: 'Naikkan',
            'aria-label': 'Naikkan bagian',
            on: {
              click: () => {
                if (index === 0) return;
                [state.blocks[index - 1], state.blocks[index]] = [state.blocks[index], state.blocks[index - 1]];
                state.dirty = true;
                renderBlocksEditor(host);
              },
            },
          },
          '↑',
        ),
        el(
          'button',
          {
            type: 'button',
            title: 'Turunkan',
            'aria-label': 'Turunkan bagian',
            on: {
              click: () => {
                if (index === state.blocks.length - 1) return;
                [state.blocks[index + 1], state.blocks[index]] = [state.blocks[index], state.blocks[index + 1]];
                state.dirty = true;
                renderBlocksEditor(host);
              },
            },
          },
          '↓',
        ),
        block.k === 'p'
          ? el(
              'button',
              {
                type: 'button',
                title: 'Jadikan kutipan',
                'aria-label': 'Jadikan kutipan',
                on: {
                  click: () => {
                    block.k = 'quote';
                    state.dirty = true;
                    renderBlocksEditor(host);
                  },
                },
              },
              '”',
            )
          : null,
        el(
          'button',
          {
            type: 'button',
            title: 'Hapus',
            'aria-label': 'Hapus bagian',
            on: {
              click: () => {
                state.blocks.splice(index, 1);
                state.dirty = true;
                renderBlocksEditor(host);
              },
            },
          },
          '×',
        ),
      ),
    );

    const body = el('div', { class: 'block__body' });

    if (block.k === 'hr') {
      body.append(el('div', { class: 'note' }, 'Garis pemisah — tidak ada isian.'));
    } else if (block.k === 'img') {
      body.append(
        el('input', {
          class: 'input mono',
          type: 'url',
          placeholder: 'https://… (URL gambar)',
          value: block.src,
          'aria-label': 'URL gambar',
          on: { input: (ev) => ((block.src = ev.target.value), (state.dirty = true)) },
        }),
        el('input', {
          class: 'input sub',
          type: 'text',
          placeholder: 'Keterangan gambar',
          value: block.cap,
          'aria-label': 'Keterangan gambar',
          on: { input: (ev) => ((block.cap = ev.target.value), (state.dirty = true)) },
        }),
      );
    } else if (block.k === 'list') {
      body.append(
        el('textarea', {
          class: 'textarea',
          rows: 3,
          placeholder: 'Satu butir per baris',
          'aria-label': 'Butir daftar',
          value: block.items.join('\n'),
          on: {
            input: (ev) => {
              block.items = ev.target.value.split('\n');
              state.dirty = true;
            },
          },
        }),
      );
    } else {
      const rows = block.k === 'p' ? 4 : 2;
      body.append(
        el('textarea', {
          class: 'textarea',
          rows,
          placeholder: block.k === 'quote' ? 'Teks kutipan' : block.k === 'code' ? 'Kode / kutipan teknis' : 'Tulis di sini…',
          'aria-label': `Isi blok ${index + 1}`,
          value: block.x,
          on: {
            input: (ev) => {
              block.x = ev.target.value;
              state.dirty = true;
            },
          },
        }),
      );
      if (block.k === 'quote') {
        body.append(
          el('div', { class: 'block__extra' },
            el('input', {
              class: 'input',
              type: 'text',
              placeholder: 'Sumber kutipan (opsional)',
              value: block.by,
              'aria-label': 'Sumber kutipan',
              on: { input: (ev) => ((block.by = ev.target.value), (state.dirty = true)) },
            }),
          ),
        );
      }
    }

    host.append(el('div', { class: 'block' }, tools, body));
  });
}

/** Tampilkan peringatan ritme bila ada 5+ blok paragraf berturut-turut. */
function updateRhythmHint() {
  const hint = document.querySelector('.rhythm-hint');
  if (!hint) return;
  let run = 0;
  let flat = false;
  for (const block of state.blocks) {
    if (block.k === 'p') {
      run += 1;
      if (run >= 5) {
        flat = true;
        break;
      }
    } else {
      run = 0;
    }
  }
  hint.hidden = !flat;
}

/** Kumpulkan payload dari formulir; kembalikan null + toast bila tidak valid. */
function collectPayload({ titleInput, dekInput, sectionInput, tagsInput }) {
  const title = titleInput.value.trim();
  const dek = dekInput.value.trim();
  const section = sectionInput.value.trim() || 'Umum';
  const tags = tagsInput.value
    .split(',')
    .map((t) => t.trim())
    .filter(Boolean);

  if (title.length < 4) {
    toast('Judul minimal 4 karakter', 'err');
    titleInput.focus();
    return null;
  }

  const body = [];
  for (const block of state.blocks) {
    const k = block.k;
    if (k === 'hr') {
      body.push({ k });
    } else if (k === 'img') {
      if (!block.src.trim()) continue;
      body.push({ k, src: block.src.trim(), cap: block.cap.trim() });
    } else if (k === 'list') {
      const items = block.items.map((s) => s.trim()).filter(Boolean);
      if (items.length) body.push({ k, items });
    } else if (k === 'quote') {
      if (!block.x.trim()) continue;
      body.push({ k, x: block.x.trim(), by: block.by.trim() });
    } else {
      if (!block.x.trim()) continue;
      body.push({ k, x: block.x.trim() });
    }
  }

  if (!body.length) {
    toast('Isi berita masih kosong', 'err');
    return null;
  }

  return { title, dek, section, tags, lang: 'id', body };
}

async function saveDraft(inputs) {
  const payload = collectPayload(inputs);
  if (!payload) return false;

  try {
    if (!state.editing.slug) {
      const res = await api('/api/articles', { method: 'POST', body: payload });
      state.editing = { slug: res.slug, rev: res.rev, cid: res.cid, status: res.status, title: res.title };
      state.dirty = false;
      history.replaceState(null, '', `/dashboard?edit=${encodeURIComponent(res.slug)}`);
      toast('Draf tersimpan');
    } else {
      const res = await api(`/api/articles/${encodeURIComponent(state.editing.slug)}`, { method: 'PUT', body: payload });
      state.editing.rev = res.rev;
      state.editing.cid = res.cid;
      state.editing.status = res.status;
      state.dirty = false;
      toast(`Versi ${res.rev} tersimpan`);
    }
    return true;
  } catch (err) {
    toast(err.message, 'err');
    return false;
  }
}

function renderPublishOutcome(host, outcome, warnings, ai) {
  const rows = (outcome.targets || []).map((t) =>
    el(
      'div',
      { class: 'field' },
      el('div', { class: 'field__label' }, `Target ${t.target} — ${t.status}`),
      el(
        'div',
        {
          class: 'field__value',
          style: t.status === 'err' ? 'color:var(--err)' : t.status === 'skip' ? 'color:var(--muted)' : '',
        },
        t.detail,
      ),
    ),
  );

  const warnBlock =
    warnings && warnings.length
      ? el(
          'div',
          { class: 'alert', style: 'border-color:var(--warn)' },
          `Catatan isi (${warnings.length}): ` +
            warnings.map((w) => `[${w.level}] ${w.field}: ${w.message}`).join(' · '),
        )
      : null;

  const renderAiBlock = (ai) => {
    if (!ai || !ai.configured) return null;
    if (ai.checked) {
      const conflictList =
        Array.isArray(ai.conflicts) && ai.conflicts.length
          ? el('ul', { style: 'margin:.35rem 0 0;padding-left:1.1rem' }, ...ai.conflicts.map((c) => el('li', {}, c)))
          : null;
      return el(
        'div',
        { class: ai.consistent ? 'alert alert--ok' : 'alert alert--err' },
        ai.consistent
          ? `AI: konsisten dengan artikel sebelumnya · inkonsistensi ${ai.trust_score}`
          : `AI: inkonsisten dengan artikel sebelumnya → inkonsistensi +1 (sekarang ${ai.trust_score}). ${ai.reason || ''}`,
        conflictList,
      );
    }
    if (ai.error) return el('div', { class: 'note' }, `Pemeriksaan AI gagal: ${ai.error}`);
    if (ai.reason) return el('div', { class: 'note' }, `AI: ${ai.reason}`);
    return null;
  };

  const recheckBtn = el(
    'button',
    {
      class: 'btn btn--sm btn--ghost',
      type: 'button',
      style: 'margin-top:.4rem',
      on: {
        click: async () => {
          recheckBtn.disabled = true;
          recheckBtn.textContent = 'Memeriksa ulang…';
          try {
            const fresh = await api(`/api/articles/${encodeURIComponent(outcome.slug)}/ai-check`, { method: 'POST' });
            const next = renderAiBlock(fresh);
            if (next) aiSlot.replaceChildren(next);
            toast(
              fresh.checked
                ? fresh.consistent
                  ? 'AI: konsisten'
                  : 'AI: inkonsisten'
                : 'AI belum bisa memeriksa (coba lagi sebentar)',
              fresh.checked && !fresh.consistent ? 'err' : 'info',
            );
          } catch (err) {
            toast(err.message, 'err');
          } finally {
            recheckBtn.disabled = false;
            recheckBtn.textContent = 'Periksa ulang dengan AI';
          }
        },
      },
    },
    'Periksa ulang dengan AI',
  );
  const aiSlot = el('div', {}, ...[renderAiBlock(ai)].filter(Boolean), recheckBtn);
  const aiBlock = ai && ai.configured ? aiSlot : null;

  host.replaceChildren(
    ...[el('div', { class: 'alert alert--ok' }, `Terbit sebagai versi ${outcome.rev}`), aiBlock, warnBlock].filter(Boolean),
    el('div', { class: 'field' }, el('div', { class: 'field__label' }, 'Kode berita (CID)'), el('div', { class: 'field__value' }, outcome.head_cid)),
    el('div', { class: 'field' }, el('div', { class: 'field__label' }, 'Kode daftar berita'), el('div', { class: 'field__value' }, outcome.index_cid)),
    el('div', { class: 'field' }, el('div', { class: 'field__label' }, 'Berkas bukti (.car)'), el('div', { class: 'field__value' }, `${outcome.car_file} · ${(outcome.car_bytes / 1024).toFixed(1)} KB · ${outcome.blocks} blok`)),
    ...rows,
  );
}

// ---------------------------------------------------------------------------
// Gerbang pra-terbit: periksa isi sebelum data diunggah keluar
// ---------------------------------------------------------------------------

async function openPublishGate(publishOut, refreshMeta) {
  const slug = state.editing && state.editing.slug;
  if (!slug) return;
  publishOut.replaceChildren(el('p', { class: 'note' }, 'Memeriksa isi sebelum terbit…'));

  let insp;
  try {
    insp = await api(`/api/articles/${encodeURIComponent(slug)}/inspect`, { method: 'POST' });
  } catch (err) {
    publishOut.replaceChildren(el('div', { class: 'alert alert--err' }, err.message));
    return;
  }
  // Tanpa temuan berisiko tinggi → langsung terbit (satu klik).
  // Ada temuan tinggi → ditahan dulu, penulis mengonfirmasi di panel pra-terbit.
  if (!insp.needs_ack) {
    await doPublish(publishOut, insp, refreshMeta, null);
    return;
  }
  renderGate(publishOut, insp, refreshMeta);
}

async function doPublish(host, insp, refreshMeta, gateBtn) {
  if (gateBtn) {
    gateBtn.disabled = true;
    gateBtn.textContent = 'Menerbitkan…';
  }
  try {
    const res = await api(`/api/articles/${encodeURIComponent(insp.slug)}/publish`, {
      method: 'POST',
      body: { acknowledge: true },
    });
    state.editing.status = 'published';
    state.editing.rev = res.publish.rev;
    refreshMeta();
    renderPublishOutcome(host, res.publish, insp.warnings, res.ai);
    toast('Berita diterbitkan ke IPFS');
  } catch (err) {
    host.replaceChildren(el('div', { class: 'alert alert--err' }, `Penerbitan gagal: ${err.message}`));
    toast('Penerbitan gagal', 'err');
  }
}

function levelTag(level) {
  const cls = level === 'tinggi' ? 'tag--high' : level === 'sedang' ? 'tag--mid' : 'tag--info';
  return el('span', { class: `tag ${cls}` }, level);
}

function renderGate(host, insp, refreshMeta) {
  const summary = el(
    'div',
    { class: 'gate__summary' },
    el('div', {}, `Versi ${insp.rev} · ${insp.blocks} bagian · ${(insp.bytes / 1024).toFixed(1)} KB`),
    el('div', { class: 'note' }, `CAR ${(insp.car_bytes / 1024).toFixed(1)} KB · indeks akan memuat ${insp.index_entries} berita`),
  );

  const targetList = el(
    'ul',
    { class: 'gate__list' },
    ...insp.targets.map((t) =>
      el(
        'li',
        {},
        el('span', { class: `tag ${t.ready ? 'tag--ok' : 'tag--idle'}` }, t.ready ? 'siap' : 'lewati'),
        el('span', {}, `${t.target}: ${t.detail}`),
      ),
    ),
  );

  const warnList = insp.warnings.length
    ? el(
        'ul',
        { class: 'gate__list' },
        ...insp.warnings.map((w) =>
          el('li', {}, levelTag(w.level), el('span', {}, `${w.field}: ${w.message}`)),
        ),
      )
    : el('p', { class: 'note', style: 'margin:.4rem 0 0' }, 'Tidak ada pola sensitif yang terdeteksi (kunci privat, token, password, email, telepon, NIK, string acak panjang).');

  const check = el('input', { type: 'checkbox', id: 'gate-ack' });
  const ack = el(
    'label',
    { class: 'gate__ack', for: 'gate-ack' },
    check,
    el(
      'span',
      {},
      insp.any_external_target
        ? 'Saya sudah memeriksa isi berita dan yakin tidak ada data pribadi atau rahasia yang ikut terkirim ke IPFS.'
        : 'Saya sudah memeriksa isi berita sebelum diterbitkan.',
    ),
  );

  const goBtn = el('button', { class: 'btn btn--primary', type: 'button', disabled: true }, 'Terbitkan sekarang');
  check.addEventListener('change', () => {
    goBtn.disabled = !check.checked;
  });

  goBtn.addEventListener('click', () => doPublish(host, insp, refreshMeta, goBtn));

  host.replaceChildren(
    el(
      'div',
      { class: 'gate' },
      el('h3', {}, 'Pra-terbit — periksa dulu'),
      summary,
      el('div', { class: 'field__label', style: 'margin-top:.75rem' }, 'Target unggahan'),
      targetList,
      el('div', { class: 'field__label', style: 'margin-top:.75rem' }, `Pemeriksaan pola sensitif (${insp.warnings.length})`),
      warnList,
      ack,
      el(
        'div',
        { class: 'btn-row' },
        goBtn,
        el(
          'button',
          { class: 'btn btn--ghost', type: 'button', on: { click: () => host.replaceChildren() } },
          'Batal',
        ),
      ),
    ),
  );
}

// ---------------------------------------------------------------------------
// Pengaturan (admin): IPFS
// ---------------------------------------------------------------------------

async function showSettings() {
  state.view = 'settings';
  state.editing = null;
  state.publishOut = null;
  setNav('settings');
  main.replaceChildren(el('p', { class: 'empty' }, 'Memuat pengaturan…'));

  let cfg;
  try {
    cfg = await api('/api/admin/settings');
  } catch (err) {
    main.replaceChildren(el('h1', { class: 'desk__title' }, 'Pengaturan'), el('div', { class: 'alert alert--err' }, err.message));
    return;
  }

  const field = (label, input) => el('div', { class: 'form-row' }, el('label', { class: 'field-label' }, label), input);
  const ipfsApi = el('input', { class: 'input mono', type: 'url', placeholder: 'http://127.0.0.1:5001', spellcheck: false });
  const ipfsGw = el('input', { class: 'input mono', type: 'url', placeholder: 'https://dweb.link', spellcheck: false });
  const status = el('p', { class: 'note' });

  ipfsApi.value = cfg.ipfs.api || '';
  ipfsGw.value = cfg.ipfs.gateway || '';
  status.textContent = `Sumber: ${cfg.ipfs.source} · node Kubo dikelola otomatis`;

  // AI pemeriksa konsistensi (OpenAI-compatible)
  const aiBase = el('input', { class: 'input mono', type: 'url', placeholder: 'https://api.openai.com/v1', spellcheck: false });
  const aiModel = el('input', { class: 'input mono', type: 'text', placeholder: 'gpt-4o-mini', spellcheck: false });
  const aiKey = el('input', { class: 'input mono', type: 'password', placeholder: 'sk-…', autocomplete: 'off' });
  const aiStatus = el('p', { class: 'note' });
  const aiFallbacks = el('textarea', {
    class: 'textarea mono',
    rows: 4,
    spellcheck: false,
    placeholder:
      'https://api.groq.com/openai/v1 | llama-3.1-8b-instant | gsk_...\nhttps://openrouter.ai/api/v1 | meta-llama/llama-3.3-70b-instruct:free | sk-or-...',
    'aria-label': 'Penyedia AI cadangan',
  });
  const aiCfg = cfg.ai || {};
  aiBase.value = aiCfg.base_url || '';
  aiModel.value = aiCfg.model || '';
  aiKey.value = '';
  aiFallbacks.value = aiCfg.fallbacks || '';
  aiKey.placeholder = aiCfg.key_set ? '•••••••• (tersimpan) — kosongkan bila tetap' : 'opsional — kosong = mode gratis tanpa key';
  aiStatus.textContent = aiCfg.enabled
    ? `AI aktif (${aiCfg.mode || 'aktif'}) — memeriksa konsistensi tiap berita baru saat terbit; inkonsisten → skor kepercayaan −1.`
    : 'Nonaktif — isi base URL & model lalu Simpan untuk mengaktifkan.';

  const testBtn = el(
    'button',
    {
      class: 'btn btn--sm btn--ghost',
      type: 'button',
      on: {
        click: async () => {
          status.textContent = 'Menguji koneksi Kubo…';
          try {
            const r = await api('/api/admin/settings/test', { method: 'POST', body: { target: 'ipfs' } });
            status.textContent = r.detail;
          } catch (err) {
            status.textContent = err.message;
          }
        },
      },
    },
    'Uji koneksi',
  );

  const save = el(
    'button',
    {
      class: 'btn btn--primary',
      type: 'button',
      on: {
        click: async () => {
          save.disabled = true;
          try {
            const saved = await api('/api/admin/settings', {
              method: 'PUT',
              body: {
                ipfs: { api: ipfsApi.value.trim(), gateway: ipfsGw.value.trim() },
                ai: { base_url: aiBase.value.trim(), model: aiModel.value.trim(), api_key: aiKey.value, fallbacks: aiFallbacks.value },
              },
            });
            ipfsApi.value = saved.ipfs.api || '';
            ipfsGw.value = saved.ipfs.gateway || '';
            status.textContent = `Sumber: ${saved.ipfs.source} · node Kubo dikelola otomatis`;
            const sa = saved.ai || {};
            aiBase.value = sa.base_url || aiBase.value.trim();
            aiModel.value = sa.model || aiModel.value.trim();
            aiKey.value = '';
            aiKey.placeholder = sa.key_set ? '•••••••• (tersimpan) — kosongkan bila tetap' : 'opsional — kosong = mode gratis tanpa key';
            aiFallbacks.value = sa.fallbacks || '';
            aiStatus.textContent = sa.enabled
              ? 'AI aktif — memeriksa konsistensi tiap berita baru saat terbit; inkonsisten → inkonsistensi +1.'
              : 'Nonaktif — isi base URL, model, dan API key untuk mengaktifkan.';
            toast('Pengaturan disimpan');
          } catch (err) {
            toast(err.message, 'err');
          } finally {
            save.disabled = false;
          }
        },
      },
    },
    'Simpan pengaturan',
  );

  main.replaceChildren(
    el('h1', { class: 'desk__title' }, 'Pengaturan'),
    el(
      'div',
      { class: 'settings-grid' },
      el(
        'section',
        { class: 'settings-block' },
        el('h2', {}, 'IPFS'),
        el(
          'p',
          { class: 'switch' },
          el('span', { class: 'tag tag--ok' }, 'selalu aktif'),
          el('span', {}, 'Penerbitan ke IPFS otomatis — Kubo diunduh & dijalankan server'),
        ),
        field('Alamat API Kubo', ipfsApi),
        field('Gateway baca publik', ipfsGw),
        status,
        el('div', { class: 'btn-row' }, testBtn),
      ),
      el(
        'section',
        { class: 'settings-block' },
        el('h2', {}, 'AI pemeriksa konsistensi'),
        field('Base URL (OpenAI-compatible)', aiBase),
        field('Model', aiModel),
        field('API key', aiKey),
        field('Penyedia cadangan (satu per baris: base_url | model | api_key)', aiFallbacks),
        aiStatus,
        el(
          'p',
          { class: 'note', style: 'margin-top:.5rem' },
          'AI aktif otomatis tanpa setelan (mode gratis, tanpa API key). Saat berita terbit, hanya artikel sebelumnya yang topiknya beririsan yang dibandingkan; inkonsisten → nilai inkonsistensi penulis +1, konsisten → tetap 0. Kalau penyedia utama gagal atau kena batas jaringan, server otomatis mencoba baris cadangan berikutnya (pakai base URL berbeda, misalnya Groq atau OpenRouter gratis). Kosongkan Base URL, Model, dan API key lalu Simpan untuk menonaktifkan.',
        ),
      ),
    ),
    el('div', { class: 'btn-row', style: 'margin-top:1.25rem' }, save),
    el(
      'p',
      { class: 'note', style: 'margin-top:1rem' },
      'Login memakai Internet Identity (ICP): tidak ada email, sandi, atau formulir daftar. Akun dibuat otomatis dari principal.',
    ),
  );
}

// ---------------------------------------------------------------------------
// Token API (otomatisasi per akun)
// ---------------------------------------------------------------------------

async function showTokens() {
  state.view = 'tokens';
  state.editing = null;
  state.publishOut = null;
  setNav('tokens');

  const listHost = el('div', {});
  const revealHost = el('div', {});
  const nameInput = el('input', {
    class: 'input',
    type: 'text',
    placeholder: 'mis. bot-publikasi',
    maxlength: '40',
    'aria-label': 'Nama token',
  });

  const createBtn = el('button', { class: 'btn btn--primary', type: 'button' }, 'Buat token');
  createBtn.addEventListener('click', async () => {
    createBtn.disabled = true;
    try {
      const res = await api('/api/tokens', { method: 'POST', body: { name: nameInput.value.trim() } });
      nameInput.value = '';
      revealHost.replaceChildren(
        el('div', { class: 'alert alert--ok' }, 'Token dibuat — salin sekarang, tidak ditampilkan lagi.'),
        el('div', { class: 'token-box' }, res.token),
        el(
          'div',
          { class: 'btn-row' },
          el('button', { class: 'btn btn--sm', type: 'button', on: { click: () => copyText(res.token) } }, 'Salin token'),
        ),
      );
      await loadTokenList();
    } catch (err) {
      toast(err.message, 'err');
    } finally {
      createBtn.disabled = false;
    }
  });

  async function loadTokenList() {
    try {
      const data = await api('/api/tokens');
      const items = data.items || [];
      if (!items.length) {
        listHost.replaceChildren(el('p', { class: 'empty' }, 'Belum ada token API.'));
        return;
      }
      const rows = items.map((t) =>
        el(
          'tr',
          {},
          el('td', {}, el('strong', {}, t.name), el('div', { class: 'note mono' }, `${t.prefix}…`)),
          el('td', { class: 'mono', style: 'font-size:.72rem' }, fmtDateShort(t.created_at)),
          el('td', { class: 'mono', style: 'font-size:.72rem' }, t.last_used_at ? fmtDateShort(t.last_used_at) : '—'),
          el(
            'td',
            {},
            el(
              'button',
              {
                class: 'btn btn--sm btn--danger',
                type: 'button',
                on: {
                  click: async () => {
                    if (!confirm(`Cabut token “${t.name}”?`)) return;
                    try {
                      await api(`/api/tokens/${t.id}`, { method: 'DELETE' });
                      toast('Token dicabut');
                      await loadTokenList();
                    } catch (err) {
                      toast(err.message, 'err');
                    }
                  },
                },
              },
              'Cabut',
            ),
          ),
        ),
      );
      listHost.replaceChildren(
        el(
          'table',
          { class: 'table' },
          el('thead', {}, el('tr', {}, ...['Nama', 'Dibuat', 'Terakhir dipakai', ''].map((h) => el('th', {}, h)))),
          el('tbody', {}, ...rows),
        ),
      );
    } catch (err) {
      listHost.replaceChildren(el('div', { class: 'alert alert--err' }, err.message));
    }
  }

  main.replaceChildren(
    el('h1', { class: 'desk__title' }, 'Token API'),
    el(
      'p',
      { class: 'desk__sub' },
      'Untuk otomatisasi: kirim header "Authorization: Bearer <token>" saat memanggil API. Tiap token mewakili akun Anda.',
    ),
    el(
      'div',
      { class: 'form-row', style: 'max-width:28rem' },
      el('label', { class: 'field-label' }, 'Nama token'),
      el('div', { class: 'dag-controls__row' }, nameInput, createBtn),
    ),
    revealHost,
    el('div', { style: 'margin-top:1.25rem' }, listHost),
    el(
      'p',
      { class: 'note', style: 'margin-top:1.25rem' },
      'Contoh: POST /api/articles?publish=1 dengan body JSON {title, section, tags, body} → artikel langsung terbit. ' +
        'Tambahkan &acknowledge=1 bila konten memuat pola sensitif. Token hanya disimpan sebagai hash; plaintext tampil sekali.',
    ),
  );
  await loadTokenList();
}

// ---------------------------------------------------------------------------
// Kelola pengguna (admin)
// ---------------------------------------------------------------------------

async function showUsers() {
  state.view = 'users';
  state.editing = null;
  setNav('users');
  main.replaceChildren(el('h1', { class: 'desk__title' }, 'Pengguna'), el('p', { class: 'desk__sub' }, 'Memuat…'));

  let users = [];
  try {
    const data = await api('/api/admin/users');
    users = data.items || [];
  } catch (err) {
    main.replaceChildren(el('div', { class: 'alert alert--err' }, err.message));
    return;
  }

  const rows = users.map((u) => {
    const roleSel = el(
      'select',
      { class: 'select', 'aria-label': `Peran ${u.handle}` },
      ...['user', 'editor', 'admin'].map((r) => el('option', { value: r, selected: r === u.role }, r)),
    );
    const statusSel = el(
      'select',
      { class: 'select', 'aria-label': `Status ${u.handle}` },
      ...['active', 'suspended'].map((s) => el('option', { value: s, selected: s === u.status }, s)),
    );

    return el(
      'tr',
      {},
      el(
        'td',
        {},
        el('strong', {}, `@${u.handle}`),
        u.email_verified ? null : el('span', { class: 'badge badge--warn', style: 'margin-left:.45rem' }, 'belum verifikasi'),
        el('div', { class: 'note' }, u.name),
        el('div', { class: 'note mono' }, u.email),
      ),
      el('td', { class: 'mono', style: 'font-size:.68rem' }, u.fingerprint),
      el('td', {}, roleSel),
      el('td', {}, statusSel),
      el(
        'td',
        {},
        el(
          'div',
          { class: 'btn-row', style: 'margin:0' },
          el(
            'button',
            {
              class: 'btn btn--sm',
              type: 'button',
              on: {
                click: async () => {
                  try {
                    await api(`/api/admin/users/${u.id}`, { method: 'PUT', body: { role: roleSel.value, status: statusSel.value } });
                    toast(`@${u.handle}: ${roleSel.value} / ${statusSel.value}`);
                  } catch (err) {
                    toast(err.message, 'err');
                  }
                },
              },
            },
            'Simpan',
          ),
        ),
      ),
    );
  });

  main.replaceChildren(
    el('h1', { class: 'desk__title' }, 'Pengguna'),
    el('p', { class: 'desk__sub' }, `${users.length} akun terdaftar`),
    el(
      'table',
      { class: 'table' },
      el('thead', {}, el('tr', {}, ...['Akun', 'Sidik kunci', 'Peran', 'Status', ''].map((h) => el('th', {}, h)))),
      el('tbody', {}, ...rows),
    ),
  );
}

// Peringatkan bila ada perubahan belum tersimpan.
window.addEventListener('beforeunload', (ev) => {
  if (state.dirty && state.view === 'editor') {
    ev.preventDefault();
    ev.returnValue = '';
  }
});

// Ekspor kecil agar mudah diuji manual di konsol.
window.__bitstract = { state, showArticles, openEditor, showUsers };
