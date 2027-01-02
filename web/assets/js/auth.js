// auth.js - login/daftar dengan email + kode OTP lewat Privy (server yang bicara ke API Privy).

import { $, api, initSite, toast } from './common.js';

const site = await initSite({ active: 'masuk' });
const nextUrl = new URLSearchParams(location.search).get('next') || '/dashboard';
if (site.me) location.replace(nextUrl);

const emailForm = $('#privy-email-form');
const codeForm = $('#privy-code-form');
const emailInput = $('#auth-email');
const codeInput = $('#auth-code');
const sendBtn = $('#send-code-btn');
const verifyBtn = $('#verify-code-btn');
const changeBtn = $('#change-email-btn');
const statusEl = $('#auth-status');
const errorBox = $('#auth-error');

let currentEmail = '';

function showError(message) {
  errorBox.hidden = !message;
  errorBox.textContent = message || '';
}

function setStatus(text) {
  statusEl.textContent = text;
}

const privyOn = Boolean(site.config && site.config.auth && site.config.auth.privy_enabled);

if (!privyOn) {
  showError('Login Privy belum diatur di server. Admin perlu mengisi PRIVY_APP_ID (dan PRIVY_CLIENT_ID bila ada) di environment.');
  setStatus('Login belum bisa dipakai.');
} else {
  emailForm.hidden = false;
  setStatus('Masukkan email untuk menerima kode masuk.');

  emailForm.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    showError('');
    const email = emailInput.value.trim().toLowerCase();
    if (!email || !email.includes('@')) {
      showError('Format email tidak valid');
      return;
    }
    sendBtn.disabled = true;
    setStatus('Mengirim kode ke email…');
    try {
      await api('/api/auth/privy/init', { method: 'POST', body: { email } });
      currentEmail = email;
      emailForm.hidden = true;
      codeForm.hidden = false;
      codeInput.value = '';
      codeInput.focus();
      setStatus(`Kode sudah dikirim ke ${email}. Cek inbox atau folder spam.`);
    } catch (err) {
      showError(err.message);
      setStatus('');
    } finally {
      sendBtn.disabled = false;
    }
  });

  codeForm.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    showError('');
    const code = codeInput.value.trim();
    if (!code) {
      showError('Kode verifikasi wajib diisi');
      return;
    }
    verifyBtn.disabled = true;
    setStatus('Memeriksa kode…');
    try {
      const res = await api('/api/auth/privy/verify', {
        method: 'POST',
        body: { email: currentEmail, code },
      });
      toast('Berhasil masuk');
      // Pengguna baru wajib mengisi username sebelum bisa menulis/terbit/token.
      if (res && res.user && res.user.needs_username) {
        location.href = `/atur-username?next=${encodeURIComponent(nextUrl)}`;
      } else {
        location.href = nextUrl;
      }
    } catch (err) {
      showError(err.message);
      setStatus('Kode salah atau sudah kedaluwarsa. Coba lagi atau minta kode baru.');
    } finally {
      verifyBtn.disabled = false;
    }
  });

  changeBtn.addEventListener('click', () => {
    showError('');
    codeForm.hidden = true;
    emailForm.hidden = false;
    setStatus('Masukkan email untuk menerima kode masuk.');
    emailInput.focus();
  });
}
