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
import { icon, osIcon } from '../icons';
import { openConfirmDialog } from '../modal';
import { showToast } from '../toast';

function renderOtpTiles(code: string): string {
  const clean = code || '•••••-•••••';
  return clean
    .split('')
    .map((ch) =>
      ch === '-'
        ? `<span class="otp-sep">-</span>`
        : `<span class="otp-tile">${escapeHtml(ch)}</span>`,
    )
    .join('');
}

export function mountDevicesView(container: HTMLElement, host: HostInfo, lang: Lang): () => void {
  const tr = t(lang);
  let disposed = false;
  let currentCode = '';
  let currentPolicy: ArbitrationPolicy = 'shared';

  const hwBadges =
    host.capabilities.hw_encoders && host.capabilities.hw_encoders.length > 0
      ? host.capabilities.hw_encoders
          .map((enc) => `<span class="badge ok">${escapeHtml(enc)}</span>`)
          .join('')
      : `<span class="badge">${escapeHtml(tr.noHwEncoders)}</span>`;

  container.innerHTML = `
    <div class="grid-2">
      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${osIcon(host.os, 18)} ${escapeHtml(tr.hostCapabilities)}</h2>
          <span class="badge ok">v${escapeHtml(host.version)}</span>
        </div>
        <div class="row" style="margin-bottom:6px">
          <strong style="font-size:15px">${escapeHtml(host.name)}</strong>
          <span class="badge">${escapeHtml(host.os)}</span>
        </div>
        <div class="kpi-grid">
          <div class="kpi-tile">
            <span class="kpi-label">Capture</span>
            <span class="kpi-value" title="${escapeHtml(host.capabilities.capture_backend)}">${escapeHtml(host.capabilities.capture_backend)}</span>
          </div>
          <div class="kpi-tile">
            <span class="kpi-label">Input</span>
            <span class="kpi-value" title="${escapeHtml(host.capabilities.input_backend)}">${escapeHtml(host.capabilities.input_backend)}</span>
          </div>
          <div class="kpi-tile">
            <span class="kpi-label">Audio</span>
            <span class="kpi-value">${host.capabilities.audio_available ? 'Ready' : 'N/A'}</span>
          </div>
          <div class="kpi-tile">
            <span class="kpi-label">FFmpeg</span>
            <span class="kpi-value">${host.capabilities.ffmpeg_available ? 'Available' : 'Missing'}</span>
          </div>
        </div>
        <div style="margin:12px 0">
          <div style="font-size:11.5px;font-weight:600;color:var(--muted);margin-bottom:6px;text-transform:uppercase;letter-spacing:0.04em">${escapeHtml(tr.hwEncoders)}</div>
          <div class="row">${hwBadges}</div>
        </div>
        <div style="margin-top:16px;padding-top:14px;border-top:1px solid var(--border)">
          <div style="font-size:11.5px;font-weight:600;color:var(--muted);margin-bottom:8px;display:flex;align-items:center;gap:5px">
            ${icon('key', 13)} ${escapeHtml(tr.currentCode)}
          </div>
          <div class="row" style="justify-content:space-between;gap:10px">
            <div class="otp-tiles" id="d-code">${renderOtpTiles('')}</div>
            <div class="row" style="gap:6px">
              <button type="button" class="btn sm" id="d-copy">${icon('copy', 13)} ${escapeHtml(tr.copyCode)}</button>
              <button type="button" class="btn sm" id="d-rotate">${icon('refresh', 13)} ${escapeHtml(tr.rotateCode)}</button>
            </div>
          </div>
        </div>
      </div>

      <div class="card">
        <div class="card-title-row" style="flex-wrap:wrap">
          <h2 class="card-title">${icon('users', 18)} ${escapeHtml(tr.liveViewers)}</h2>
          <div class="segmented" id="d-policy-seg" role="group" aria-label="${escapeHtml(tr.arbitrationPolicy)}">
            <button type="button" data-policy="shared" class="active">${escapeHtml(tr.policyShared.split(' (')[0])}</button>
            <button type="button" data-policy="single_lock">${escapeHtml(tr.policySingleLock.split(' (')[0])}</button>
            <button type="button" data-policy="host_priority">${escapeHtml(tr.policyHostPriority.split(' (')[0])}</button>
          </div>
        </div>
        <div id="d-session-meta" class="row" style="margin-bottom:12px;font-size:12px;color:var(--muted)"></div>
        <div id="d-viewers"></div>
      </div>

      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${icon('wifi', 18)} ${escapeHtml(tr.lanHosts)}</h2>
          <button type="button" class="btn sm" id="d-scan">${icon('refresh', 13)} ${escapeHtml(tr.scanLan)}</button>
        </div>
        <div id="d-lan-list"></div>
      </div>

      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${icon('alert', 18)} ${escapeHtml(tr.pendingApprovals)}</h2>
        </div>
        <div id="d-pending"></div>
      </div>

      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${icon('shield', 18)} ${escapeHtml(tr.trustedDevices)}</h2>
        </div>
        <div id="d-trusted"></div>
      </div>
    </div>
    <div id="d-modal"></div>
  `;

  const codeEl = container.querySelector('#d-code') as HTMLElement;
  const policySeg = container.querySelector('#d-policy-seg') as HTMLElement;
  const sessionMetaEl = container.querySelector('#d-session-meta') as HTMLElement;
  const viewersEl = container.querySelector('#d-viewers') as HTMLElement;
  const lanList = container.querySelector('#d-lan-list') as HTMLElement;
  const pendingEl = container.querySelector('#d-pending') as HTMLElement;
  const trustedEl = container.querySelector('#d-trusted') as HTMLElement;
  const modalHost = container.querySelector('#d-modal') as HTMLElement;

  const syncPolicyButtons = (policy: ArbitrationPolicy) => {
    currentPolicy = policy;
    policySeg.querySelectorAll<HTMLButtonElement>('[data-policy]').forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.policy === policy);
    });
  };

  policySeg.querySelectorAll<HTMLButtonElement>('[data-policy]').forEach((btn) => {
    btn.onclick = async () => {
      const next = (btn.dataset.policy || 'shared') as ArbitrationPolicy;
      if (next === currentPolicy) return;
      syncPolicyButtons(next);
      await setArbitrationPolicy(next).catch(() => {});
      showToast(tr.policyUpdated, 'info');
      refreshSessions();
    };
  });

  const renderSessions = (summary: HostSessionSummary) => {
    syncPolicyButtons(summary.policy);
    sessionMetaEl.innerHTML = `
      <span class="badge">${escapeHtml(summary.encoder_backend || '-')}</span>
      <span class="badge">${escapeHtml(summary.capture_backend || '-')}</span>
      <span class="badge ok">${summary.viewers.length} active</span>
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
                ${osIcon(v.os, 15)}
                <strong>${escapeHtml(v.device_name)}</strong>
                <span class="badge">${escapeHtml(v.transport)}</span>
                <span class="badge ${isViewOnly ? 'warn' : 'ok'}">${escapeHtml(isViewOnly ? tr.roleViewOnly : tr.roleController)}</span>
                ${v.has_input_lock && summary.policy === 'single_lock' ? `<span class="badge ok">${icon('lock', 11)} ${escapeHtml(tr.inputLockYou)}</span>` : ''}
              </div>
              <div style="font-size:12px;color:var(--muted);margin-top:5px">
                Display: ${escapeHtml(v.display_id)} · ${Math.round(v.fps)} fps · ${v.bitrate_kbps} kbps · RTT ${escapeHtml(rttText)} · Drop ${v.dropped_frames}
              </div>
            </div>
            <div class="row" style="gap:6px">
              <button type="button" class="btn sm" data-role-sid="${escapeHtml(v.session_id)}" data-next-role="${nextRole}">
                ${icon(isViewOnly ? 'unlock' : 'lock', 13)} ${escapeHtml(isViewOnly ? tr.makeController : tr.makeViewOnly)}
              </button>
              ${
                showGrantLock
                  ? `<button type="button" class="btn sm primary" data-lock-sid="${escapeHtml(v.session_id)}">${icon('key', 13)} ${escapeHtml(tr.grantLock)}</button>`
                  : ''
              }
              <button type="button" class="btn sm danger" data-kick-sid="${escapeHtml(v.session_id)}" data-kick-name="${escapeHtml(v.device_name)}">${icon('x', 13)} ${escapeHtml(tr.kickViewer)}</button>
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
        showToast(tr.roleUpdated, 'info');
        refreshSessions();
      };
    });

    viewersEl.querySelectorAll<HTMLButtonElement>('[data-lock-sid]').forEach((btn) => {
      btn.onclick = async () => {
        const sid = btn.dataset.lockSid || '';
        await setSessionRole(sid, 'controller', true).catch(() => {});
        showToast(tr.roleUpdated, 'success');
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
        showToast(tr.viewerKicked, 'warn');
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

  const refreshAll = async () => {
    const [codeRes, lanRes, pendingRes, trustedRes] = await Promise.all([
      apiFetch<{ code: string }>('/api/devices/code').catch(() => ({ code: '' })),
      apiFetch<DiscoveredHost[]>('/api/discovery/lan').catch(() => []),
      apiFetch<PendingApproval[]>('/api/devices/pending').catch(() => []),
      apiFetch<TrustedDevice[]>('/api/devices').catch(() => []),
    ]);

    if (disposed) return;
    if (codeRes.code) {
      currentCode = codeRes.code;
      codeEl.innerHTML = renderOtpTiles(codeRes.code);
    }

    lanList.innerHTML =
      lanRes.length === 0
        ? `<p style="color:var(--muted);font-size:13px">${escapeHtml(tr.noLanHosts)}</p>`
        : lanRes
            .map((h) => {
              const proto = h.tls ? 'https' : 'http';
              const addr = h.addresses[0] || 'localhost';
              const url = `${proto}://${addr}:${h.port}`;
              return `<div class="lan-host-card">
                <div style="min-width:0">
                  <div class="row" style="gap:6px">${osIcon(h.os, 15)}<strong>${escapeHtml(h.name)}</strong><span class="badge">${escapeHtml(h.os)}</span></div>
                  <div style="font-size:12px;color:var(--muted);margin-top:3px">${escapeHtml(url)}</div>
                </div>
                <a class="btn sm primary" href="${escapeHtml(url)}" target="_blank" rel="noopener" style="text-decoration:none">${icon('external-link', 13)} ${escapeHtml(tr.connectBtn)}</a>
              </div>`;
            })
            .join('');

    pendingEl.innerHTML =
      pendingRes.length === 0
        ? `<p style="color:var(--muted);font-size:13px">-</p>`
        : pendingRes
            .map(
              (p) => `<div class="pending-card">
                <div>
                  <div class="row" style="gap:6px">${osIcon(p.os, 15)}<strong>${escapeHtml(p.device_name)}</strong><span class="badge warn">${escapeHtml(p.os)}</span></div>
                  <div style="font-size:12px;color:var(--muted);margin-top:3px">${escapeHtml(p.remote_addr)}</div>
                </div>
                <div class="row">
                  <button type="button" class="btn sm primary" data-app="${escapeHtml(p.request_id)}">${icon('check', 13)} ${escapeHtml(tr.approve)}</button>
                  <button type="button" class="btn sm danger" data-deny="${escapeHtml(p.request_id)}">${icon('x', 13)} ${escapeHtml(tr.deny)}</button>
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
        showToast(tr.approve, 'success');
        refreshAll();
      };
    });
    pendingEl.querySelectorAll<HTMLButtonElement>('[data-deny]').forEach((b) => {
      b.onclick = async () => {
        await apiFetch('/api/devices/approve', {
          method: 'POST',
          body: JSON.stringify({ request_id: b.dataset.deny, approved: false }),
        });
        showToast(tr.deny, 'warn');
        refreshAll();
      };
    });

    trustedEl.innerHTML =
      trustedRes.length === 0
        ? `<p style="color:var(--muted);font-size:13px">-</p>`
        : trustedRes
            .map(
              (d) => `<div class="lan-host-card">
                <div style="min-width:0">
                  <div class="row" style="gap:6px">${osIcon(d.os, 15)}<strong>${escapeHtml(d.name)}</strong><span class="badge">${escapeHtml(d.os)}</span></div>
                  <div style="font-size:11px;color:var(--muted);margin-top:3px;font-family:monospace">${escapeHtml(d.device_id)}</div>
                </div>
                <button type="button" class="btn sm danger" data-rev="${escapeHtml(d.device_id)}">${icon('trash', 13)} ${escapeHtml(tr.revoke)}</button>
              </div>`,
            )
            .join('');

    trustedEl.querySelectorAll<HTMLButtonElement>('[data-rev]').forEach((b) => {
      b.onclick = async () => {
        await apiFetch(`/api/devices/${encodeURIComponent(b.dataset.rev || '')}`, {
          method: 'DELETE',
        });
        showToast(tr.revoke, 'warn');
        refreshAll();
      };
    });
  };

  (container.querySelector('#d-copy') as HTMLButtonElement).onclick = () => {
    if (!currentCode) return;
    navigator.clipboard?.writeText(currentCode).then(
      () => showToast(tr.copied, 'success'),
      () => showToast(currentCode, 'info'),
    );
  };

  (container.querySelector('#d-scan') as HTMLButtonElement).onclick = () => {
    refreshAll();
    refreshSessions();
  };

  (container.querySelector('#d-rotate') as HTMLButtonElement).onclick = async () => {
    const res = await apiFetch<{ code: string }>('/api/devices/rotate-code', { method: 'POST' });
    currentCode = res.code;
    codeEl.innerHTML = renderOtpTiles(res.code);
    showToast(tr.codeRotated, 'success');
  };

  refreshAll();
  refreshSessions();
  const pollTimer = window.setInterval(refreshSessions, 2000);

  return () => {
    disposed = true;
    window.clearInterval(pollTimer);
  };
}
