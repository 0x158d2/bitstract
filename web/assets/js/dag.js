// dag.js - graf Merkle DAG interaktif ala peta gelembung (force-directed, canvas 2D).
//
// Fitur:
//   - simulasi fisika: gelembung tolak-menolak, tautan menarik seperti pegas, gravitasi ke tengah
//   - geser gelembung (drag) -> posisi bebas, tidak pernah terkunci
//   - geser latar = pan, roda tetikus = zoom ke arah kursor, klik ganda latar = sesuaikan layar
//   - hover = sorot gelembung + tautannya, panel info menampilkan detail blok
//   - klik gelembung artikel = buka berita; tombol "Putar ulang" = panaskan ulang simulasi
//   - warna mengikuti variabel CSS (mode terang/gelap)

import { el, copyText } from './common.js';

const TAU = Math.PI * 2;
const MONO = '"IBM Plex Mono", ui-monospace, Consolas, monospace';

// parameter simulasi
const REPULSE = 6200;
const SPRING = 0.03;
const LINK_GAP = 54;
const GRAVITY = 0.016;
const DAMPING = 0.82;
const ALPHA_DECAY = 0.975;
const ALPHA_MIN = 0.004;

function radiusFor(node) {
  const base = node.kind === 'index' ? 30 : node.kind === 'author' ? 28 : 16;
  const size = Math.max(64, node.size || 0);
  return Math.min(56, Math.max(14, base + Math.sqrt(size) * 0.22));
}

function truncate(text, max) {
  const s = String(text || '');
  return s.length > max ? `${s.slice(0, Math.max(1, max - 1))}…` : s;
}

function readColors(host) {
  const cs = getComputedStyle(host);
  const v = (name, fallback) => (cs.getPropertyValue(name) || '').trim() || fallback;
  return {
    paper: v('--paper', '#f7f4ec'),
    paper2: v('--paper-2', '#efeade'),
    ink: v('--ink', '#16130f'),
    inkSoft: v('--ink-soft', '#443c33'),
    muted: v('--muted', '#7b7162'),
    rule: v('--rule', '#cfc7b4'),
    accent: v('--accent', '#9e2b1f'),
    ok: v('--ok', '#1f6b3a'),
    err: v('--err', '#9e2b1f'),
  };
}

export function renderDagGraph(host, graph) {
  if (host._dag) {
    host._dag.destroy();
    host._dag = null;
  }
  host.replaceChildren();

  const nodes = (graph.nodes || []).map((n) => ({
    ...n,
    x: 0,
    y: 0,
    vx: 0,
    vy: 0,
    r: radiusFor(n),
    dragging: false,
    pinned: false,
  }));
  if (!nodes.length) {
    host.append(el('p', { class: 'empty' }, 'Graf kosong.'));
    return null;
  }

  const byId = new Map(nodes.map((n) => [n.id, n]));
  const links = (graph.edges || [])
    .filter((e) => byId.has(e.from) && byId.has(e.to))
    .map((e) => ({ ...e, a: byId.get(e.from), b: byId.get(e.to) }));

  // Posisi awal: lingkaran, supaya simulasi "mekar" dari tengah.
  nodes.forEach((node, i) => {
    const angle = (i / nodes.length) * TAU + (i % 3) * 0.35;
    const rad = 46 + Math.sqrt(i) * 28;
    node.x = Math.cos(angle) * rad;
    node.y = Math.sin(angle) * rad;
  });

  let colors = readColors(host);

  const canvas = el('canvas', {
    class: 'dag-board',
    tabindex: '0',
    'aria-label': 'Graf Merkle DAG interaktif: geser gelembung untuk mengatur tata letak',
  });
  // Panel info menempel di dalam ruang graf (pojok kiri-bawah) supaya tidak
  // hilang saat kursor bergeser meninggalkan gelembung.
  const info = el('div', { class: 'dag-info', hidden: true });
  const stage = el('div', { class: 'dag-stage' }, canvas, info);
  const count = el('span', { class: 'dag-count' }, `${nodes.length} simpul · ${links.length} tautan`);
  const reheatBtn = el('button', { class: 'btn btn--sm', type: 'button' }, 'Putar ulang');
  const fitBtn = el('button', { class: 'btn btn--sm', type: 'button' }, 'Sesuaikan layar');

  host.append(el('div', { class: 'dag-shell' }, el('div', { class: 'dag-toolbar' }, reheatBtn, fitBtn, count), stage));

  const ctx = canvas.getContext('2d');
  const view = { camX: 0, camY: 0, k: 1 };
  const sim = { alpha: 1 };
  let hovered = null;
  let selected = null; // simpul terakhir yang disorot -> panel info tetap tampil
  let drag = null;
  let raf = 0;

  // --- koordinat ----------------------------------------------------------
  function size() {
    return { w: canvas.clientWidth || 640, h: canvas.clientHeight || 380 };
  }
  function toScreen(node) {
    const { w, h } = size();
    return {
      x: (node.x - view.camX) * view.k + w / 2,
      y: (node.y - view.camY) * view.k + h / 2,
    };
  }
  function toWorld(px, py) {
    const { w, h } = size();
    return {
      x: (px - w / 2) / view.k + view.camX,
      y: (py - h / 2) / view.k + view.camY,
    };
  }
  function hit(px, py) {
    for (let i = nodes.length - 1; i >= 0; i--) {
      const node = nodes[i];
      const p = toScreen(node);
      const r = node.r * view.k + 3;
      if ((px - p.x) ** 2 + (py - p.y) ** 2 <= r * r) return node;
    }
    return null;
  }
  function localPoint(ev) {
    const rect = canvas.getBoundingClientRect();
    return { x: ev.clientX - rect.left, y: ev.clientY - rect.top };
  }

  // --- fisika -------------------------------------------------------------
  function tick() {
    const alpha = sim.alpha;
    const n = nodes.length;

    // tolak-menolak
    for (let i = 0; i < n; i++) {
      const a = nodes[i];
      for (let j = i + 1; j < n; j++) {
        const b = nodes[j];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let d2 = dx * dx + dy * dy;
        if (d2 < 0.01) {
          dx = 0.1 + Math.random() * 0.1;
          dy = 0.1 + Math.random() * 0.1;
          d2 = dx * dx + dy * dy;
        }
        const d = Math.sqrt(d2);
        const minD = a.r + b.r + 14;
        let force = (REPULSE * ((a.r + b.r) / 42)) / d2;
        if (d < minD) force += (minD - d) * 0.12;
        const fx = (dx / d) * force * alpha;
        const fy = (dy / d) * force * alpha;
        a.vx -= fx;
        a.vy -= fy;
        b.vx += fx;
        b.vy += fy;
      }
    }

    // pegas pada tautan
    for (const l of links) {
      const dx = l.b.x - l.a.x;
      const dy = l.b.y - l.a.y;
      const d = Math.hypot(dx, dy) || 1;
      const rest = l.a.r + l.b.r + LINK_GAP;
      const f = (d - rest) * SPRING * alpha;
      const fx = (dx / d) * f;
      const fy = (dy / d) * f;
      l.a.vx += fx;
      l.a.vy += fy;
      l.b.vx -= fx;
      l.b.vy -= fy;
    }

    // gravitasi ke tengah + integrasi
    for (const node of nodes) {
      if (node.dragging || node.pinned) continue;
      node.vx += -node.x * GRAVITY * alpha;
      node.vy += -node.y * GRAVITY * alpha;
      node.vx *= DAMPING;
      node.vy *= DAMPING;
      const speed = Math.hypot(node.vx, node.vy);
      if (speed > 12) {
        node.vx *= 12 / speed;
        node.vy *= 12 / speed;
      }
      node.x += node.vx;
      node.y += node.vy;
    }

    sim.alpha *= ALPHA_DECAY;
    if (sim.alpha < ALPHA_MIN) sim.alpha = 0;
  }

  // --- gambar -------------------------------------------------------------
  function draw() {
    const dpr = window.devicePixelRatio || 1;
    const { w, h } = size();
    const cw = Math.round(w * dpr);
    const ch = Math.round(h * dpr);
    if (canvas.width !== cw || canvas.height !== ch) {
      canvas.width = cw;
      canvas.height = ch;
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);

    // tautan
    for (const l of links) {
      const active = hovered && (l.a === hovered || l.b === hovered);
      const p1 = toScreen(l.a);
      const p2 = toScreen(l.b);
      const dx = p2.x - p1.x;
      const dy = p2.y - p1.y;
      const dist = Math.hypot(dx, dy) || 1;
      const ux = dx / dist;
      const uy = dy / dist;
      const r1 = l.a.r * view.k + 2;
      const r2 = l.b.r * view.k + 4;
      if (dist <= r1 + r2 + 2) continue;

      const x1 = p1.x + ux * r1;
      const y1 = p1.y + uy * r1;
      const x2 = p2.x - ux * r2;
      const y2 = p2.y - uy * r2;

      ctx.lineWidth = active ? 1.4 : 1;
      ctx.strokeStyle = active ? colors.accent : colors.rule;
      ctx.beginPath();
      ctx.moveTo(x1, y1);
      ctx.lineTo(x2, y2);
      ctx.stroke();

      // panah kecil di ujung tautan
      const ah = 6;
      ctx.fillStyle = active ? colors.accent : colors.rule;
      ctx.beginPath();
      ctx.moveTo(x2, y2);
      ctx.lineTo(x2 - ux * ah - uy * ah * 0.55, y2 - uy * ah + ux * ah * 0.55);
      ctx.lineTo(x2 - ux * ah + uy * ah * 0.55, y2 - uy * ah - ux * ah * 0.55);
      ctx.closePath();
      ctx.fill();

      const edgeText = l.kind === 'prev' ? 'prev' : l.kind === 'index-prev' ? 'indeks lama' : null;
      if (edgeText && dist > 76) {
        ctx.font = `400 9px ${MONO}`;
        ctx.fillStyle = colors.muted;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(edgeText, (x1 + x2) / 2, (y1 + y2) / 2 - 7);
      }
    }

    // gelembung
    for (const node of nodes) {
      const p = toScreen(node);
      const r = Math.max(4, node.r * view.k);
      const isHover = hovered === node;

      ctx.beginPath();
      ctx.arc(p.x, p.y, r, 0, TAU);
      ctx.fillStyle = colors.paper2;
      ctx.fill();

      ctx.lineWidth = isHover ? 1.8 : 1.2;
      ctx.strokeStyle = node.missing
        ? colors.err
        : node.kind === 'index'
          ? colors.accent
          : node.kind === 'author'
            ? colors.accent
            : node.sig_ok === false
              ? colors.err
              : colors.inkSoft;
      if (node.missing) ctx.setLineDash([4, 3]);
      ctx.stroke();
      ctx.setLineDash([]);

      const isAuthorNode = node.kind === 'author';
      const rawLabel = isAuthorNode
        ? String(node.label || node.slug || '').replace(/^@/, '')
        : node.kind === 'index'
          ? 'indeks'
          : node.kind === 'article'
            ? `rev ${node.rev}`
            : node.missing
              ? 'hilang'
              : 'blok';
      const fitChars = Math.max(6, Math.floor((r * 2.0) / 6.6));
      const label = truncate(rawLabel, fitChars);
      const subText = isAuthorNode
        ? `inkonsistensi ${node.trust === undefined || node.trust === null ? 0 : node.trust}`
        : node.title;

      if (r >= 11) {
        const showSub = Boolean(subText) && (isAuthorNode ? r >= 22 : r >= 31);
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillStyle = colors.ink;
        ctx.font = `${r >= 27 ? 600 : 500} ${Math.max(9, Math.min(13, r * 0.42))}px ${MONO}`;
        ctx.fillText(label, p.x, showSub ? p.y - 6 : p.y);

        if (showSub) {
          ctx.font = `400 ${Math.max(8, Math.min(10.5, r * 0.29))}px ${MONO}`;
          ctx.fillStyle = colors.muted;
          ctx.fillText(truncate(subText, Math.max(10, Math.floor((r * 2.1) / 5.2))), p.x, p.y + 8);
        }
      }
    }

    // Pil judul mengambang tepat di atas gelembung yang sedang disorot.
    if (hovered) {
      const p = toScreen(hovered);
      const r = Math.max(4, hovered.r * view.k);
      const text = truncate(hovered.title || hovered.slug || hovered.id, 38);
      ctx.font = `500 10.5px ${MONO}`;
      const bw = ctx.measureText(text).width + 16;
      const bh = 20;
      let bx = p.x - bw / 2;
      let by = p.y - r - bh - 10;
      if (by < 6) by = p.y + r + 10;
      bx = Math.max(6, Math.min(w - bw - 6, bx));
      ctx.fillStyle = colors.ink;
      ctx.beginPath();
      if (ctx.roundRect) ctx.roundRect(bx, by, bw, bh, 3);
      else ctx.rect(bx, by, bw, bh);
      ctx.fill();
      ctx.fillStyle = colors.paper;
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(text, bx + bw / 2, by + bh / 2 + 0.5);
    }
  }

  // --- panel info ---------------------------------------------------------
  function renderInfo(node) {
    if (!node) {
      info.hidden = true;
      info.replaceChildren();
      return;
    }
    info.hidden = false;

    const kindLabel =
      node.kind === 'index'
        ? 'blok indeks'
        : node.kind === 'author'
          ? 'akun penulis'
          : node.kind === 'article'
            ? `artikel · versi ${node.rev}`
            : node.missing
              ? 'blok hilang'
              : 'blok';
    const sig = node.sig_ok === null || node.sig_ok === undefined ? null : node.sig_ok ? 'tanda tangan sah' : 'tanda tangan TIDAK sah';

    const closeBtn = el(
      'button',
      {
        class: 'dag-info__close',
        type: 'button',
        title: 'Tutup info',
        'aria-label': 'Tutup panel info',
        on: {
          click: () => {
            selected = null;
            hovered = null;
            renderInfo(null);
            ensureLoop();
          },
        },
      },
      '×',
    );

    info.replaceChildren(
      closeBtn,
      el(
        'h3',
        { title: node.id },
        node.title ||
          (node.kind === 'index' ? 'Node indeks' : node.kind === 'author' ? `@${node.slug || ''}` : node.missing ? 'Blok hilang' : 'Blok'),
      ),
      el(
        'div',
        { class: 'dag-info__meta' },
        node.kind === 'author'
          ? `${kindLabel}${node.trust === undefined || node.trust === null ? '' : ` · inkonsistensi ${node.trust}`} · kode akun di bawah`
          : `${kindLabel} · ${node.size} byte${sig ? ` · ${sig}` : ''}`,
      ),
      node.slug
        ? el('div', { class: 'dag-info__slug' }, node.kind === 'author' ? `@${node.slug}` : `/${node.slug}`)
        : '',
      el('div', { class: 'dag-info__cid', title: node.id }, node.id),
      el(
        'div',
        { class: 'btn-row', style: 'margin:.45rem 0 0' },
        node.kind === 'article' && node.slug
          ? el('a', { class: 'btn btn--sm', href: `/berita/${encodeURIComponent(node.slug)}` }, 'Buka berita →')
          : '',
        node.kind === 'author' && node.slug
          ? el('a', { class: 'btn btn--sm', href: `/penulis/${encodeURIComponent(node.slug)}` }, 'Profil penulis →')
          : '',
        el('button', { class: 'btn btn--sm btn--ghost', type: 'button', on: { click: () => copyText(node.id) } }, 'Salin CID'),
      ),
    );
  }

  // --- interaksi ----------------------------------------------------------
  canvas.addEventListener('pointerdown', (ev) => {
    const p = localPoint(ev);
    const node = hit(p.x, p.y);
    if (canvas.setPointerCapture) {
      try {
        canvas.setPointerCapture(ev.pointerId);
      } catch {
        /* pointer sintetis / sudah dilepas */
      }
    }

    if (node) {
      const wp = toWorld(p.x, p.y);
      drag = { node, pointerId: ev.pointerId, offX: node.x - wp.x, offY: node.y - wp.y, startX: p.x, startY: p.y, moved: false };
      node.dragging = true;
      node.pinned = false;
      node.vx = 0;
      node.vy = 0;
      hovered = node;
      selected = node;
      renderInfo(selected);
    } else {
      drag = { node: null, pointerId: ev.pointerId, startX: p.x, startY: p.y, camX: view.camX, camY: view.camY, moved: false };
    }
    canvas.classList.add('dragging');
    ensureLoop();
  });

  canvas.addEventListener('pointermove', (ev) => {
    const p = localPoint(ev);

    if (drag && drag.pointerId === ev.pointerId) {
      if (!drag.moved && Math.hypot(p.x - drag.startX, p.y - drag.startY) > 4) drag.moved = true;
      if (drag.node) {
        const wp = toWorld(p.x, p.y);
        drag.node.x = wp.x + drag.offX;
        drag.node.y = wp.y + drag.offY;
        drag.node.vx = 0;
        drag.node.vy = 0;
        sim.alpha = Math.max(sim.alpha, 0.12);
      } else {
        view.camX = drag.camX - (p.x - drag.startX) / view.k;
        view.camY = drag.camY - (p.y - drag.startY) / view.k;
      }
      ensureLoop();
      return;
    }

    const node = hit(p.x, p.y);
    if (node !== hovered) {
      hovered = node;
      canvas.style.cursor = node ? 'pointer' : 'grab';
      // Saat kursor meninggalkan gelembung, panel info tetap menampilkan simpul terakhir.
      if (node) {
        selected = node;
        renderInfo(selected);
      }
      ensureLoop();
    }
  });

  function endDrag(ev) {
    if (!drag || drag.pointerId !== ev.pointerId) return;
    const { node, moved } = drag;
    if (node) {
      node.dragging = false;
      node.vx = 0;
      node.vy = 0;
      // Gelembung yang sengaja digeser tetap di tempat sampai "Putar ulang" ditekan.
      if (moved) node.pinned = true;
    }
    drag = null;
    canvas.classList.remove('dragging');

    if (node && !moved && node.kind === 'article' && node.slug) {
      location.href = `/berita/${encodeURIComponent(node.slug)}`;
      return;
    }
    if (!node && !moved) {
      // Klik latar kosong = bersihkan pilihan dan tutup panel info.
      selected = null;
      hovered = null;
      renderInfo(null);
    }
    if (node) sim.alpha = Math.max(sim.alpha, 0.22);
    ensureLoop();
  }
  canvas.addEventListener('pointerup', endDrag);
  canvas.addEventListener('pointercancel', endDrag);
  canvas.addEventListener('pointerleave', () => {
    if (drag) return;
    if (hovered) {
      // Kursor keluar kanvas: sorotan dilepas, panel info tetap menampilkan simpul terakhir.
      hovered = null;
      canvas.style.cursor = 'grab';
      renderInfo(selected);
      ensureLoop();
    }
  });

  canvas.addEventListener(
    'wheel',
    (ev) => {
      ev.preventDefault();
      const p = localPoint(ev);
      const before = toWorld(p.x, p.y);
      const factor = Math.exp(-ev.deltaY * 0.0015);
      view.k = Math.min(2.8, Math.max(0.3, view.k * factor));
      const after = toWorld(p.x, p.y);
      view.camX += before.x - after.x;
      view.camY += before.y - after.y;
      ensureLoop();
    },
    { passive: false },
  );

  canvas.addEventListener('dblclick', (ev) => {
    const p = localPoint(ev);
    if (!hit(p.x, p.y)) {
      fitView();
      ensureLoop();
    }
  });

  function fitView() {
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const node of nodes) {
      minX = Math.min(minX, node.x - node.r);
      maxX = Math.max(maxX, node.x + node.r);
      minY = Math.min(minY, node.y - node.r);
      maxY = Math.max(maxY, node.y + node.r);
    }
    const { w, h } = size();
    const gx = Math.max(60, maxX - minX);
    const gy = Math.max(60, maxY - minY);
    view.k = Math.min(2.2, Math.max(0.3, Math.min((w - 56) / gx, (h - 56) / gy)));
    view.camX = (minX + maxX) / 2;
    view.camY = (minY + maxY) / 2;
  }

  reheatBtn.addEventListener('click', () => {
    for (const node of nodes) {
      node.dragging = false;
      node.pinned = false;
      node.vx += (Math.random() - 0.5) * 7;
      node.vy += (Math.random() - 0.5) * 7;
    }
    sim.alpha = 1;
    ensureLoop();
  });
  fitBtn.addEventListener('click', () => {
    fitView();
    ensureLoop();
  });

  // --- loop ---------------------------------------------------------------
  function frame() {
    raf = 0;
    const moving = sim.alpha > 0 || (drag && drag.node);
    if (sim.alpha > 0) tick();
    draw();
    if (moving) ensureLoop();
  }
  function ensureLoop() {
    if (!raf) raf = requestAnimationFrame(frame);
  }

  const ro = new ResizeObserver(() => ensureLoop());
  ro.observe(stage);

  const mq = window.matchMedia('(prefers-color-scheme: dark)');
  const onTheme = () => {
    colors = readColors(host);
    ensureLoop();
  };
  if (mq.addEventListener) mq.addEventListener('change', onTheme);

  canvas.style.cursor = 'grab';
  sim.alpha = 1;
  ensureLoop();

  function destroy() {
    if (raf) cancelAnimationFrame(raf);
    ro.disconnect();
    if (mq.removeEventListener) mq.removeEventListener('change', onTheme);
    if (host._dag === handle) host._dag = null;
  }
  const handle = { destroy };
  host._dag = handle;

  // Biarkan simulasi "mekar" dulu, lalu sesuaikan kamera ke tata letak akhirnya.
  setTimeout(() => {
    if (host._dag === handle) {
      fitView();
      ensureLoop();
    }
  }, 1400);

  return handle;
}
