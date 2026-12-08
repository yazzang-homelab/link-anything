import { apiFetch, DiscoveredHost, HostInfo, PendingApproval, TrustedDevice } from '../api';
import { Lang, t } from '../i18n';

export function mountDevicesView(container: HTMLElement, host: HostInfo, lang: Lang): () => void {
  const tr = t(lang);

  container.innerHTML = `
    <div class="grid-2">
      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${tr.hostCapabilities}</h2>
        <p style="margin:6px 0"><strong>${escapeHtml(host.name)}</strong> <span class="badge">${escapeHtml(host.os)}</span> <span class="badge ok">v${escapeHtml(host.version)}</span></p>
        <div class="row" style="margin:10px 0">
          <span class="badge">Capture: ${escapeHtml(host.capabilities.capture_backend)}</span>
          <span class="badge">Input: ${escapeHtml(host.capabilities.input_backend)}</span>
          <span class="badge">${host.capabilities.audio_available ? 'Audio: On' : 'Audio: N/A'}</span>
          <span class="badge">${host.capabilities.ffmpeg_available ? 'ffmpeg: Yes' : 'ffmpeg: No'}</span>
        </div>
        <div class="row" style="margin-top:14px">
          <span style="font-size:13px;color:var(--muted)">${tr.currentCode}: <strong id="d-code">•••••-•••••</strong></span>
          <button class="btn sm" id="d-rotate">${tr.rotateCode}</button>
        </div>
      </div>

      <div class="card">
        <div class="row" style="justify-content:space-between;margin-bottom:10px">
          <h2 style="margin:0;font-size:18px">${tr.lanHosts}</h2>
          <button class="btn sm" id="d-scan">${tr.scanLan}</button>
        </div>
        <div id="d-lan-list"></div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${tr.pendingApprovals}</h2>
        <div id="d-pending"></div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${tr.trustedDevices}</h2>
        <div id="d-trusted"></div>
      </div>
    </div>
  `;

  const codeEl = container.querySelector('#d-code') as HTMLElement;
  const lanList = container.querySelector('#d-lan-list') as HTMLElement;
  const pendingEl = container.querySelector('#d-pending') as HTMLElement;
  const trustedEl = container.querySelector('#d-trusted') as HTMLElement;

  const refreshAll = async () => {
    const [codeRes, lanRes, pendingRes, trustedRes] = await Promise.all([
      apiFetch<{ code: string }>('/api/devices/code').catch(() => ({ code: '' })),
      apiFetch<DiscoveredHost[]>('/api/discovery/lan').catch(() => []),
      apiFetch<PendingApproval[]>('/api/devices/pending').catch(() => []),
      apiFetch<TrustedDevice[]>('/api/devices').catch(() => []),
    ]);

    if (codeRes.code) codeEl.textContent = codeRes.code;

    lanList.innerHTML =
      lanRes.length === 0
        ? `<p style="color:var(--muted);font-size:13px">${tr.noLanHosts}</p>`
        : lanRes
            .map((h) => {
              const proto = h.tls ? 'https' : 'http';
              const addr = h.addresses[0] || 'localhost';
              const url = `${proto}://${addr}:${h.port}`;
              return `<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${escapeHtml(h.name)}</strong> <span class="badge">${escapeHtml(h.os)}</span><div style="font-size:12px;color:var(--muted)">${escapeHtml(url)}</div></div>
                <a class="btn sm primary" href="${escapeHtml(url)}" target="_blank" rel="noopener" style="text-decoration:none">${tr.connectBtn}</a>
              </div>`;
            })
            .join('');

    pendingEl.innerHTML =
      pendingRes.length === 0
        ? `<p style="color:var(--muted);font-size:13px">-</p>`
        : pendingRes
            .map(
              (p) => `<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${escapeHtml(p.device_name)}</strong> <span class="badge">${escapeHtml(p.os)}</span><div style="font-size:12px;color:var(--muted)">${escapeHtml(p.remote_addr)}</div></div>
                <div class="row">
                  <button class="btn sm primary" data-app="${escapeHtml(p.request_id)}">${tr.approve}</button>
                  <button class="btn sm danger" data-deny="${escapeHtml(p.request_id)}">${tr.deny}</button>
                </div>
              </div>`,
            )
            .join('');

    pendingEl.querySelectorAll<HTMLButtonElement>('[data-app]').forEach((b) => {
      b.onclick = async () => {
        await apiFetch('/api/devices/approve', {
          method: 'POST',
          body: JSON.stringify({ request_id: b.dataset.app, approved: true }),
        });
        refreshAll();
      };
    });
    pendingEl.querySelectorAll<HTMLButtonElement>('[data-deny]').forEach((b) => {
      b.onclick = async () => {
        await apiFetch('/api/devices/approve', {
          method: 'POST',
          body: JSON.stringify({ request_id: b.dataset.deny, approved: false }),
        });
        refreshAll();
      };
    });

    trustedEl.innerHTML =
      trustedRes.length === 0
        ? `<p style="color:var(--muted);font-size:13px">-</p>`
        : trustedRes
            .map(
              (d) => `<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${escapeHtml(d.name)}</strong> <span class="badge">${escapeHtml(d.os)}</span><div style="font-size:11px;color:var(--muted)">${escapeHtml(d.device_id)}</div></div>
                <button class="btn sm danger" data-rev="${escapeHtml(d.device_id)}">${tr.revoke}</button>
              </div>`,
            )
            .join('');

    trustedEl.querySelectorAll<HTMLButtonElement>('[data-rev]').forEach((b) => {
      b.onclick = async () => {
        await apiFetch(`/api/devices/${encodeURIComponent(b.dataset.rev || '')}`, {
          method: 'DELETE',
        });
        refreshAll();
      };
    });
  };

  (container.querySelector('#d-scan') as HTMLButtonElement).onclick = () => refreshAll();
  (container.querySelector('#d-rotate') as HTMLButtonElement).onclick = async () => {
    const res = await apiFetch<{ code: string }>('/api/devices/rotate-code', { method: 'POST' });
    codeEl.textContent = res.code;
  };

  refreshAll();
  return () => {};
}

function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c] || c));
}
