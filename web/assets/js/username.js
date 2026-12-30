// username.js - halaman wajib isi username (onboarding setelah login Internet Identity).

import { $, api, initSite, toast } from './common.js';

const site = await initSite({ active: 'masuk' });
const nextUrl = new URLSearchParams(location.search).get('next') || '/dashboard';

if (!site.me) {
  location.replace(`/masuk?next=${encodeURIComponent('/atur-username')}`);
} else {
  const form = $('#username-form');
  const handleInput = $('#un-handle');
  const nameInput = $('#un-name');
  const errBox = $('#un-error');
  const btn = $('#un-submit');

  if (site.me.username_set) {
    document.querySelector('.auth h1').textContent = 'Ubah username';
    handleInput.value = site.me.handle || '';
    nameInput.value = site.me.name || '';
  }

  // hanya huruf kecil, angka, _ dan -
  handleInput.addEventListener('input', () => {
    const clean = handleInput.value.toLowerCase().replace(/[^a-z0-9_-]/g, '');
    if (clean !== handleInput.value) handleInput.value = clean;
  });

  form.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    errBox.hidden = true;

    const handle = handleInput.value.trim();
    if (handle.length < 3) {
      errBox.hidden = false;
      errBox.textContent = 'Username minimal 3 karakter';
      return;
    }

    btn.disabled = true;
    try {
      const res = await api('/api/auth/username', {
        method: 'POST',
        body: { handle, name: nameInput.value.trim() },
      });
      toast(`Username disimpan: @${res.user.handle}`);
      location.href = nextUrl;
    } catch (err) {
      errBox.hidden = false;
      errBox.textContent = err.message;
      btn.disabled = false;
    }
  });
}
