// verify.js - verifikasi publik dari CID atau berkas .car.

import { $, el, api, initSite, fmtDate, renderVerifyReport, shortCid, cidChip, toast } from './common.js';
import { renderDagGraph } from './dag.js';

const site = await initSite({ active: 'verifikasi' });

const form = $('#verify-form');
const cidInput = $('#cid-input');
const carInput = $('#car-input');
const resultHost = $('#verify-result');
const submitBtn = $('#verify-submit');
const dagSection = $('#dag-section');
const dagTitle = $('#dag-title');
const dagNote = $('#dag-note');
const dagCanvas = $('#dag-canvas');

// Peta penulis per kategori: akun (kode akun) -> berita -> revisi
const dagSectionFilter = $('#dag-section-filter');
for (const name of ['Semua', ...((site.config && site.config.sections) || ['AI', 'Ekonomi', 'Crypto', 'Umum'])]) {
  dagSectionFilter.append(el('option', { value: name }, name));
}

$('#index-graph-btn').addEventListener('click', () => {
  const section = dagSectionFilter.value;
  const qs = new URLSearchParams();
  if (section !== 'Semua') qs.set('section', section);
  const path = `/api/dag/authors${qs.toString() ? `?${qs}` : ''}`;
  const judul = `Peta penulis — ${section === 'Semua' ? 'semua kategori' : `kategori ${section}`}`;
  showGraph(path, judul);
  dagSection.scrollIntoView({ behavior: 'smooth', block: 'start' });
});

/** Ambil graf dari path API lalu render sebagai peta gelembung interaktif. */
async function showGraph(path, title) {
  dagSection.hidden = false;
  dagTitle.textContent = title || 'Graf Merkle DAG';
  dagNote.textContent = 'Memuat graf…';
  dagCanvas.replaceChildren();
  try {
    const graph = await api(path);
    if (!graph.nodes || !graph.nodes.length) {
      dagNote.textContent = 'Belum ada berita terbit untuk filter ini.';
      dagCanvas.replaceChildren();
      return;
    }
    renderDagGraph(dagCanvas, graph);
    const kinds = { article: 'artikel', index: 'indeks', author: 'akun penulis', lain: 'blok', missing: 'blok hilang' };
    dagNote.textContent = `root ${kinds[graph.kind] || graph.kind} · ${shortCid(graph.root, 14, 8)} · CID = sha256 isi blok`;
  } catch (err) {
    dagNote.textContent = err.message;
  }
}

// Kalau halaman dibuka dengan ?cid=... langsung periksa.
const preset = new URLSearchParams(location.search).get('cid');
if (preset) {
  cidInput.value = preset;
  runVerify();
}

form.addEventListener('submit', (ev) => {
  ev.preventDefault();
  runVerify();
});

form.addEventListener('reset', () => {
  resultHost.hidden = true;
  resultHost.replaceChildren();
});

carInput.addEventListener('change', () => {
  if (carInput.files && carInput.files[0]) cidInput.value = '';
});

async function runVerify() {
  const file = carInput.files && carInput.files[0];
  const cid = cidInput.value.trim();

  if (!file && !cid) {
    toast('Isi CID atau pilih berkas .car', 'err');
    return;
  }

  submitBtn.disabled = true;
  submitBtn.textContent = 'Memeriksa…';
  try {
    let report;
    if (file) {
      if (file.size > 8 * 1024 * 1024) {
        throw new Error('Berkas .car melebihi 8 MB');
      }
      report = await api('/api/verify', { method: 'POST', body: file });
    } else {
      report = await api(`/api/verify/${encodeURIComponent(cid)}`);
    }
    showReport(report);
  } catch (err) {
    resultHost.hidden = false;
    resultHost.replaceChildren(
      el('div', { class: 'alert alert--err' }, err.message),
      el(
        'p',
        { class: 'note' },
        'Jika blok tidak ada di node ini, unduh berkas .car dari halaman berita lalu unggah di sini, atau jalankan CLI dengan --gateway.',
      ),
    );
  } finally {
    submitBtn.disabled = false;
    submitBtn.textContent = 'Periksa';
  }
}

function showReport(report) {
  resultHost.hidden = false;
  const nodes = [];

  nodes.push(el('p', { class: 'kicker', style: 'margin:0' }, report.kind === 'bs.article/1' ? 'Node artikel' : 'Node ' + report.kind));

  const art = report.article;
  if (art) {
    nodes.push(
      el('h2', {}, art.title),
      el(
        'div',
        { class: 'byline', style: 'margin-bottom:1rem' },
        el('a', { href: `/berita/${art.slug}`, style: 'text-decoration:none' }, el('strong', {}, 'Buka berita →')),
        el('span', {}, `${art.author_name} (@${art.author_handle})`),
        el('span', {}, '·'),
        el('span', {}, fmtDate(art.created)),
        el('span', {}, '·'),
        el('span', {}, `revisi ${art.rev}`),
      ),
    );
  }

  const host = el('div', {});
  renderVerifyReport(host, report);
  nodes.push(host);

  // Visualisasi Merkle DAG dari blok yang baru diverifikasi.
  if (report.root) {
    showGraph(`/api/dag/${encodeURIComponent(report.root)}`, 'Graf DAG — blok yang diverifikasi');
  }

  if (art && art.author_fingerprint) {
    nodes.push(
      el(
        'p',
        { class: 'note', style: 'margin-top:1rem' },
        `Cocokkan sidik kunci ${art.author_fingerprint} dengan yang tertera di halaman penulis. `,
        `CID root: ${shortCid(report.root, 16, 10)}.`,
      ),
    );
  }

  resultHost.replaceChildren(...nodes);
}
