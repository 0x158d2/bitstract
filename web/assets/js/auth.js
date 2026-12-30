// auth.js - login dengan Internet Identity (SDK ICP @dfinity/auth-client, dibundel lokal di /assets/vendor).

import { $, api, initSite, toast } from './common.js';
import { AuthClient } from '/assets/vendor/icp-auth-client.js';

const site = await initSite({ active: 'masuk' });
const nextUrl = new URLSearchParams(location.search).get('next') || '/dashboard';
if (site.me) location.replace(nextUrl);

const btn = $('#ii-login');
const statusEl = $('#ii-status');
const errorBox = $('#auth-error');

function showError(message) {
  errorBox.hidden = false;
  errorBox.textContent = message;
}

async function masukDenganPrincipal(principal) {
  const res = await api('/api/auth/icp', { method: 'POST', body: { principal } });
  toast('Berhasil masuk');
  // Pengguna baru wajib mengisi username sebelum bisa memakai fitur tulis/terbit/token.
  if (res && res.user && res.user.needs_username) {
    location.href = `/atur-username?next=${encodeURIComponent(nextUrl)}`;
  } else {
    location.href = nextUrl;
  }
}

try {
  const authClient = await AuthClient.create();
  const principal = () => authClient.getIdentity().getPrincipal().toText();

  if (await authClient.isAuthenticated()) {
    statusEl.textContent = 'Sesi Internet Identity ditemukan — memproses…';
    await masukDenganPrincipal(principal());
  } else {
    btn.disabled = false;
    statusEl.textContent = 'Tanpa email, sandi, atau daftar. Klik tombol lalu pilih akun Internet Identity kamu.';

    btn.addEventListener('click', async () => {
      btn.disabled = true;
      statusEl.textContent = 'Membuka Internet Identity…';
      try {
        await authClient.login({
          identityProvider: 'https://identity.ic0.app',
          maxTimeToLive: BigInt(8 * 60 * 60 * 1_000_000_000),
          onSuccess: async () => {
            try {
              await masukDenganPrincipal(principal());
            } catch (err) {
              showError(err.message);
              btn.disabled = false;
              statusEl.textContent = '';
            }
          },
          onError: () => {
            showError('Login Internet Identity gagal atau dibatalkan');
            btn.disabled = false;
            statusEl.textContent = '';
          },
        });
      } catch (err) {
        showError(err.message || String(err));
        btn.disabled = false;
        statusEl.textContent = '';
      }
    });
  }
} catch (err) {
  showError(`SDK ICP gagal dimuat: ${err.message || err}`);
}
