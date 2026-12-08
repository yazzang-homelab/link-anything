import {
  apiFetch,
  ArbitrationPolicy,
  DiscoveredHost,
  escapeHtml,
  fetchRemoteSessions,
  HostInfo,
  HostSessionSummary,
  InputRole,
  kickSession,
  PendingApproval,
  setArbitrationPolicy,
  setSessionRole,
  TrustedDevice,
} from '../api';
import { Lang, t } from '../i18n';
import { openConfirmDialog } from '../modal';

export function mountDevicesView(container: HTMLElement, host: HostInfo, lang: Lang): () => void {
  const tr = t(lang);
  let disposed = false;

  const hwBadges =
    host.capabilities.hw_encoders && host.capabilities.hw_encoders.length > 0
      ? host.capabilities.hw_encoders
          .map((enc) => `<span class="badge ok">${escapeHtml(enc)}</span>`)
          .join('')
      : `<span class="badge">${escapeHtml(tr.noHwEncoders)}</span>`;

  container.innerHTML = `
    <div class="grid-2">
      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${escapeHtml(tr.hostCapabilities)}</h2>
        <p style="margin:6px 0"><strong>${escapeHtml(host.name)}</strong> <span class="badge">${escapeHtml(host.os)}</span> <span class="badge ok">v${escapeHtml(host.version)}</span></p>
        <div class="row" style="margin:10px 0">
          <span class="badge">Capture: ${escapeHtml(host.capabilities.capture_backend)}</span>
          <span class="badge">Input: ${escapeHtml(host.capabilities.input_backend)}</span>
          <span class="badge">${host.capabilities.audio_available ? 'Audio: On' : 'Audio: N/A'}</span>
          <span class="badge">${host.capabilities.ffmpeg_available ? 'ffmpeg: Yes' : 'ffmpeg: No'}</span>
        </div>
        <div style="margin:10px 0">
          <div style="font-size:12px;color:var(--muted);margin-bottom:6px">${escapeHtml(tr.hwEncoders)}</div>
          <div class="row">${hwBadges}</div>
        </div>
        <div class="row" style="margin-top:14px">
          <span style="font-size:13px;color:var(--muted)">${escapeHtml(tr.currentCode)}: <strong id="d-code">•••••-•••••</strong></span>
          <button type="button" class="btn sm" id="d-rotate">${escapeHtml(tr.rotateCode)}</button>
        </div>
      </div>

      <div class="card">
        <div class="row" style="justify-content:space-between;margin-bottom:10px">
          <h2 style="margin:0;font-size:18px">${escapeHtml(tr.liveViewers)}</h2>
          <div class="row" style="gap:6px">
            <label for="d-policy" style="font-size:12px;color:var(--muted)">${escapeHtml(tr.arbitrationPolicy)}</label>
            <select id="d-policy" style="width:auto;padding:5px 10px;font-size:12px">
              <option value="shared">${escapeHtml(tr.policyShared)}</option>
              <option value="single_lock">${escapeHtml(tr.policySingleLock)}</option>
              <option value="host_priority">${escapeHtml(tr.policyHostPriority)}</option>
            </select>
          </div>
        </div>
        <div id="d-session-meta" class="row" style="margin-bottom:8px;font-size:12px;color:var(--muted)"></div>
        <div id="d-viewers"></div>
      </div>

      <div class="card">
        <div class="row" style="justify-content:space-between;margin-bottom:10px">
          <h2 style="margin:0;font-size:18px">${escapeHtml(tr.lanHosts)}</h2>
          <button type="button" class="btn sm" id="d-scan">${escapeHtml(tr.scanLan)}</button>
        </div>
        <div id="d-lan-list"></div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${escapeHtml(tr.pendingApprovals)}</h2>
        <div id="d-pending"></div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${escapeHtml(tr.trustedDevices)}</h2>
        <div id="d-trusted"></div>
      </div>
    </div>
    <div id="d-modal"></div>
  `;

  const codeEl = container.querySelector('#d-code') as HTMLElement;
  const policySel = container.querySelector('#d-policy') as HTMLSelectElement;
  const sessionMetaEl = container.querySelector('#d-session-meta') as HTMLElement;
  const viewersEl = container.querySelector('#d-viewers') as HTMLElement;
  const lanList = container.querySelector('#d-lan-list') as HTMLElement;
  const pendingEl = container.querySelector('#d-pending') as HTMLElement;
  const trustedEl = container.querySelector('#d-trusted') as HTMLElement;
  const modalHost = container.querySelector('#d-modal') as HTMLElement;

  const renderSessions = (summary: HostSessionSummary) => {
    if (document.activeElement !== policySel) {
      policySel.value = summary.policy;
    }
    sessionMetaEl.innerHTML = `
      <span class="badge">${escapeHtml(summary.encoder_backend || '-')}</span>
      <span class="badge">${escapeHtml(summary.capture_backend || '-')}</span>
      <span>${summary.viewers.length} active</span>
    `;

    if (summary.viewers.length === 0) {
      viewersEl.innerHTML = `<p style="color:var(--muted);font-size:13px;margin:6px 0">${escapeHtml(tr.noLiveViewers)}</p>`;
      return;
    }

    viewersEl.innerHTML = summary.viewers
      .map((v) => {
        const isViewOnly = v.role === 'view_only';
        const nextRole: InputRole = isViewOnly ? 'controller' : 'view_only';
        const rttText = v.rtt_ms != null ? `${v.rtt_ms} ms` : '-';
        const showGrantLock = summary.policy === 'single_lock' && !v.has_input_lock;
        return `
          <div class="viewer-row">
            <div class="viewer-info">
              <div class="row" style="gap:6px">
                <strong>${escapeHtml(v.device_name)}</strong>
                <span class="badge">${escapeHtml(v.os)}</span>
                <span class="badge">${escapeHtml(v.transport)}</span>
                <span class="badge ${isViewOnly ? 'warn' : 'ok'}">${escapeHtml(isViewOnly ? tr.roleViewOnly : tr.roleController)}</span>
                ${v.has_input_lock && summary.policy === 'single_lock' ? `<span class="badge ok">${escapeHtml(tr.inputLockYou)}</span>` : ''}
              </div>
              <div style="font-size:12px;color:var(--muted);margin-top:4px">
                Display: ${escapeHtml(v.display_id)} · ${Math.round(v.fps)} fps · ${v.bitrate_kbps} kbps · RTT ${escapeHtml(rttText)} · Drop ${v.dropped_frames}
              </div>
            </div>
            <div class="row" style="gap:6px">
              <button type="button" class="btn sm" data-role-sid="${escapeHtml(v.session_id)}" data-next-role="${nextRole}">
                ${escapeHtml(isViewOnly ? tr.makeController : tr.makeViewOnly)}
              </button>
              ${
                showGrantLock
                  ? `<button type="button" class="btn sm primary" data-lock-sid="${escapeHtml(v.session_id)}">${escapeHtml(tr.grantLock)}</button>`
                  : ''
              }
              <button type="button" class="btn sm danger" data-kick-sid="${escapeHtml(v.session_id)}" data-kick-name="${escapeHtml(v.device_name)}">${escapeHtml(tr.kickViewer)}</button>
            </div>
          </div>
        `;
      })
      .join('');

    viewersEl.querySelectorAll<HTMLButtonElement>('[data-role-sid]').forEach((btn) => {
      btn.onclick = async () => {
        const sid = btn.dataset.roleSid || '';
        const nextRole = (btn.dataset.nextRole || 'controller') as InputRole;
        await setSessionRole(sid, nextRole).catch(() => {});
        refreshSessions();
      };
    });

    viewersEl.querySelectorAll<HTMLButtonElement>('[data-lock-sid]').forEach((btn) => {
      btn.onclick = async () => {
        const sid = btn.dataset.lockSid || '';
        await setSessionRole(sid, 'controller', true).catch(() => {});
        refreshSessions();
      };
    });

    viewersEl.querySelectorAll<HTMLButtonElement>('[data-kick-sid]').forEach((btn) => {
      btn.onclick = async () => {
        const sid = btn.dataset.kickSid || '';
        const name = btn.dataset.kickName || sid;
        const ok = await openConfirmDialog(modalHost, {
          title: tr.kickViewer,
          message: `${tr.kickViewerConfirm} (${name})`,
          confirmLabel: tr.kickViewer,
          cancelLabel: tr.cancel,
          danger: true,
        });
        if (!ok) return;
        await kickSession(sid).catch(() => {});
        refreshSessions();
      };
    });
  };

  const refreshSessions = async () => {
    if (disposed) return;
    try {
      const summary = await fetchRemoteSessions();
      if (!disposed) renderSessions(summary);
    } catch {
      // endpoint might be unavailable on older host
    }
  };

  policySel.onchange = async () => {
    const policy = policySel.value as ArbitrationPolicy;
    await setArbitrationPolicy(policy).catch(() => {});
    refreshSessions();
  };

  const refreshAll = async () => {
    const [codeRes, lanRes, pendingRes, trustedRes] = await Promise.all([
      apiFetch<{ code: string }>('/api/devices/code').catch(() => ({ code: '' })),
      apiFetch<DiscoveredHost[]>('/api/discovery/lan').catch(() => []),
      apiFetch<PendingApproval[]>('/api/devices/pending').catch(() => []),
      apiFetch<TrustedDevice[]>('/api/devices').catch(() => []),
    ]);

    if (disposed) return;
    if (codeRes.code) codeEl.textContent = codeRes.code;

    lanList.innerHTML =
      lanRes.length === 0
        ? `<p style="color:var(--muted);font-size:13px">${escapeHtml(tr.noLanHosts)}</p>`
        : lanRes
            .map((h) => {
              const proto = h.tls ? 'https' : 'http';
              const addr = h.addresses[0] || 'localhost';
              const url = `${proto}://${addr}:${h.port}`;
              return `<div class="row" style="justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--border)">
                <div><strong>${escapeHtml(h.name)}</strong> <span class="badge">${escapeHtml(h.os)}</span><div style="font-size:12px;color:var(--muted)">${escapeHtml(url)}</div></div>
                <a class="btn sm primary" href="${escapeHtml(url)}" target="_blank" rel="noopener" style="text-decoration:none">${escapeHtml(tr.connectBtn)}</a>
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
                  <button type="button" class="btn sm primary" data-app="${escapeHtml(p.request_id)}">${escapeHtml(tr.approve)}</button>
                  <button type="button" class="btn sm danger" data-deny="${escapeHtml(p.request_id)}">${escapeHtml(tr.deny)}</button>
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
                <button type="button" class="btn sm danger" data-rev="${escapeHtml(d.device_id)}">${escapeHtml(tr.revoke)}</button>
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

  (container.querySelector('#d-scan') as HTMLButtonElement).onclick = () => {
    refreshAll();
    refreshSessions();
  };
  (container.querySelector('#d-rotate') as HTMLButtonElement).onclick = async () => {
    const res = await apiFetch<{ code: string }>('/api/devices/rotate-code', { method: 'POST' });
    codeEl.textContent = res.code;
  };

  refreshAll();
  refreshSessions();
  const pollTimer = window.setInterval(refreshSessions, 2000);

  return () => {
    disposed = true;
    window.clearInterval(pollTimer);
  };
}
