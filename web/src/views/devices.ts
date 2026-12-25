import {
  ApiError,
  apiFetch,
  ArbitrationPolicy,
  DiscoveredHost,
  escapeHtml,
  fetchRemoteSessions,
  getOrCreateViewerId,
  HostInfo,
  HostSessionSummary,
  kickSession,
  PendingApproval,
  setArbitrationPolicy,
  setSessionRole,
  TrustedDevice,
  ViewerSessionInfo,
} from '../api';
import { copyText } from '../clipboard';
import { describeError } from '../errors';
import { fill, Lang, t, Translations } from '../i18n';
import { icon, IconName, osIcon } from '../icons';
import { openConfirmDialog } from '../modal';
import { showToast } from '../toast';

const SESSIONS_EVERY_MS = 2000;
const DEVICES_EVERY_MS = 5000;

function codeTiles(code: string): string {
  return Array.from(code || '•••••-•••••', (ch) =>
    ch === '-'
      ? '<span class="otp-sep">-</span>'
      : `<span class="otp-tile">${escapeHtml(ch)}</span>`,
  ).join('');
}

/** Addresses of the home network come first; most phones cannot open the others. */
function hostUrl(found: DiscoveredHost): string {
  const address = found.addresses.find((a) => !a.includes(':')) ?? found.addresses[0] ?? 'localhost';
  const name = address.includes(':') ? `[${address}]` : address;
  return `${found.tls ? 'https' : 'http'}://${name}:${found.port}`;
}

function template(tr: Translations, host: HostInfo): string {
  const e = escapeHtml;
  const { capture_backend, input_backend, hw_encoders } = host.capabilities;
  const policies: Array<[ArbitrationPolicy, string]> = [
    ['shared', tr.policyShared],
    ['single_lock', tr.policySingleLock],
    ['host_priority', tr.policyHostPriority],
  ];
  const fact = (label: string, value: string) => `<div><dt>${e(label)}</dt><dd>${e(value)}</dd></div>`;
  return `
    <div class="devices">
      <div class="card attention" id="d-pending-card" hidden>
        <h2 class="card-title">${icon('alert', 18)} ${e(tr.pendingApprovals)}</h2>
        <div id="d-pending" aria-live="polite"></div>
      </div>
      <p class="card-note" id="d-readonly" hidden>${icon('lock', 15)} ${e(tr.devicesReadOnly)}</p>
      <div class="grid-2">
        <div class="card" id="d-code-card">
          <h2 class="card-title">${icon('key', 18)} ${e(tr.currentCode)}</h2>
          <p class="field-hint">${e(tr.codeNote)}</p>
          <div class="otp-tiles" id="d-code"></div>
          <div class="card-actions">
            <button type="button" class="btn" id="d-copy">${icon('copy', 15)} ${e(tr.copy)}</button>
            <button type="button" class="btn" id="d-rotate">${icon('refresh', 15)} ${e(tr.rotateCode)}</button>
          </div>
        </div>

        <div class="card">
          <h2 class="card-title">${icon('monitor', 18)} ${e(tr.liveViewers)}</h2>
          <div class="field" id="d-policy-field">
            <label for="d-policy">${e(tr.arbitrationPolicy)}</label>
            <select id="d-policy">${policies.map(([value, label]) => `<option value="${value}">${e(label)}</option>`).join('')}</select>
          </div>
          <div id="d-viewers"></div>
        </div>

        <div class="card">
          <h2 class="card-title">${icon('shield', 18)} ${e(tr.trustedDevices)}</h2>
          <div id="d-trusted"></div>
        </div>

        <div class="card">
          <div class="card-title-row">
            <h2 class="card-title">${icon('wifi', 18)} ${e(tr.lanHosts)}</h2>
            <button type="button" class="btn icon-btn" id="d-scan" title="${e(tr.scanLan)}" aria-label="${e(tr.scanLan)}">${icon('refresh', 15)}</button>
          </div>
          <div id="d-lan"></div>
        </div>

        <div class="card">
          <h2 class="card-title">${osIcon(host.os, 18)} ${e(tr.hostCapabilities)}</h2>
          <dl class="facts">
            ${fact(tr.hostName, host.name)}
            ${fact(tr.version, host.version)}
            ${fact(tr.diagCapture, capture_backend)}
            ${fact(tr.hostInput, input_backend)}
            ${fact(tr.hwEncoders, hw_encoders?.join(', ') || tr.noHwEncoders)}
          </dl>
        </div>
      </div>
    </div>
    <div id="d-modal"></div>
  `;
}

export function mountDevicesView(container: HTMLElement, host: HostInfo, lang: Lang): () => void {
  const tr = t(lang);
  container.innerHTML = template(tr, host);
  const $ = <T extends HTMLElement = HTMLElement>(id: string) =>
    container.querySelector<T>(`#${id}`)!;
  const policyEl = $<HTMLSelectElement>('d-policy');
  const modalHost = $('d-modal');
  const ownId = getOrCreateViewerId();
  const formatTime = new Intl.DateTimeFormat(lang, { dateStyle: 'medium', timeStyle: 'short' });

  let disposed = false;
  let code = '';
  let policy: ArbitrationPolicy | '' = '';
  let readOnly = false;

  const shown = new Map<string, string>();
  /** Changes a list only when there is something new, so that a button never goes away under a finger. */
  const setHtml = (id: string, html: string) => {
    if (shown.get(id) === html) return;
    shown.set(id, html);
    $(id).innerHTML = html;
  };
  const note = (text: string) => `<p class="empty-note">${escapeHtml(text)}</p>`;
  const button = (action: string, id: string, name: IconName, label: string, cls = '') =>
    `<button type="button" class="btn ${cls}" data-act="${action}" data-id="${escapeHtml(id)}">${icon(name, 15)} ${escapeHtml(label)}</button>`;
  const badge = (label: string, cls = '') => `<span class="badge ${cls}">${escapeHtml(label)}</span>`;

  /** Codes, approvals and rights belong to the PC and the devices that may control it. */
  const setReadOnly = (on: boolean) => {
    readOnly = on;
    $('d-readonly').hidden = !on;
    $('d-code-card').hidden = on;
    $('d-policy-field').hidden = on;
    if (on) $('d-pending-card').hidden = true;
  };
  const isRefusal = (err: unknown) => err instanceof ApiError && err.status === 403;

  /** Runs a change and says how it went. */
  const change = async (work: () => Promise<unknown>, done: string, explain = describeError) => {
    try {
      await work();
      showToast(done, 'success');
    } catch (err) {
      showToast(explain(tr, err), 'error');
    }
    if (!disposed) await Promise.all([loadSessions(), loadDevices()]);
  };

  // --- Sessions -----------------------------------------------------------------------------------

  const viewerHtml = (viewer: ViewerSessionInfo) => {
    const watching = viewer.role === 'view_only';
    const id = viewer.session_id;
    const locking = policy === 'single_lock';
    return `
      <div class="device-row" data-session="${escapeHtml(id)}">
        <div class="device-info">
          <div class="device-name">${osIcon(viewer.os, 16)} <strong>${escapeHtml(viewer.device_name)}</strong>
            ${viewer.device_id === ownId ? badge(tr.thisDevice) : ''}
            ${watching ? badge(tr.roleViewOnly, 'warn') : ''}
            ${locking && viewer.has_input_lock ? badge(tr.inControl, 'ok') : ''}
          </div>
          <small class="device-stats"></small>
        </div>
        ${
          readOnly
            ? ''
            : `<div class="device-actions">
                ${locking && !viewer.has_input_lock && !watching ? button('grant', id, 'key', tr.grantLock, 'primary') : ''}
                ${watching ? button('allow', id, 'unlock', tr.makeController) : button('watch', id, 'eye', tr.makeViewOnly)}
                ${button('kick', id, 'x', tr.kickViewer, 'danger')}
              </div>`
        }
      </div>
    `;
  };

  let viewers: ViewerSessionInfo[] = [];
  const showSessions = (summary: HostSessionSummary) => {
    policy = summary.policy;
    if (policyEl.value !== policy) policyEl.value = policy;
    viewers = summary.viewers;
    setHtml('d-viewers', viewers.map(viewerHtml).join('') || note(tr.noLiveViewers));
    for (const viewer of viewers) {
      const el = $('d-viewers').querySelector(`[data-session="${CSS.escape(viewer.session_id)}"] .device-stats`);
      const display = host.displays.find((d) => d.id === viewer.display_id)?.name ?? viewer.display_id;
      el!.textContent = [
        display,
        ...(viewer.fps > 0 ? [`${Math.ceil(viewer.fps)} fps`, `${viewer.bitrate_kbps} kbps`] : [tr.stillPicture]),
        viewer.rtt_ms != null ? `${viewer.rtt_ms} ms` : '',
      ]
        .filter(Boolean)
        .join(' · ');
    }
  };

  const loadSessions = async () => {
    try {
      const summary = await fetchRemoteSessions();
      if (!disposed) showSessions(summary);
    } catch (err) {
      // Later the last known list stays.
      if (!disposed && !shown.has('d-viewers')) setHtml('d-viewers', note(describeError(tr, err)));
    }
  };

  policyEl.onchange = async () => {
    const wanted = policyEl.value as ArbitrationPolicy;
    // The PC decides; until it has agreed, the old choice stays visible.
    if (policy) policyEl.value = policy;
    policyEl.disabled = true;
    await change(
      async () => showSessions(await setArbitrationPolicy(wanted)),
      tr.policyUpdated,
      (texts, err) =>
        err instanceof ApiError && err.status === 409 && wanted === 'host_priority'
          ? texts.policyNoHostPriority
          : describeError(texts, err),
    );
    policyEl.disabled = false;
  };

  // --- Paired devices -----------------------------------------------------------------------------

  let trusted: TrustedDevice[] = [];
  const trustedHtml = (device: TrustedDevice) => `
    <div class="device-row">
      <div class="device-info">
        <div class="device-name">${osIcon(device.os, 16)} <strong>${escapeHtml(device.name)}</strong>
          ${device.device_id === ownId ? badge(tr.thisDevice) : ''}
          ${device.view_only ? badge(tr.roleViewOnly, 'warn') : ''}
        </div>
        <small>${escapeHtml(fill(tr.lastSeen, { time: formatTime.format(device.last_seen * 1000) }))}</small>
      </div>
      ${readOnly ? '' : `<div class="device-actions">${button('revoke', device.device_id, 'trash', tr.revoke, 'danger')}</div>`}
    </div>
  `;
  const pendingHtml = (request: PendingApproval) => `
    <div class="device-row">
      <div class="device-info">
        <div class="device-name">${osIcon(request.os, 16)} <strong>${escapeHtml(request.device_name)}</strong></div>
        <small>${escapeHtml(request.remote_addr)}</small>
      </div>
      <div class="device-actions">
        ${button('approve', request.request_id, 'check', tr.approve, 'primary')}
        ${button('deny', request.request_id, 'x', tr.deny)}
      </div>
    </div>
  `;

  const loadManagement = async () => {
    try {
      const [codeRes, pending] = await Promise.all([
        apiFetch<{ code: string }>('/api/devices/code'),
        apiFetch<PendingApproval[]>('/api/devices/pending'),
      ]);
      if (disposed) return;
      if (readOnly) setReadOnly(false);
      code = codeRes.code;
      setHtml('d-code', codeTiles(code));
      setHtml('d-pending', pending.map(pendingHtml).join(''));
      $('d-pending-card').hidden = pending.length === 0;
    } catch (err) {
      if (!disposed && isRefusal(err)) setReadOnly(true);
    }
  };
  const loadTrusted = async () => {
    try {
      const list = await apiFetch<TrustedDevice[]>('/api/devices');
      if (disposed) return;
      trusted = list.sort((a, b) => b.last_seen - a.last_seen);
      setHtml('d-trusted', trusted.map(trustedHtml).join('') || note(tr.noTrustedDevices));
    } catch (err) {
      if (!disposed && !shown.has('d-trusted')) setHtml('d-trusted', note(describeError(tr, err)));
    }
  };
  const loadDevices = async () => {
    await loadManagement();
    await loadTrusted();
  };

  // --- Other PCs ----------------------------------------------------------------------------------

  const lanHtml = (found: DiscoveredHost) => {
    const url = hostUrl(found);
    return `
      <div class="device-row">
        <div class="device-info">
          <div class="device-name">${osIcon(found.os, 16)} <strong>${escapeHtml(found.name)}</strong></div>
          <small>${escapeHtml(url)}</small>
        </div>
        <div class="device-actions">
          <a class="btn primary" href="${escapeHtml(url)}" target="_blank" rel="noopener">${icon('external-link', 15)} ${escapeHtml(tr.connectBtn)}</a>
        </div>
      </div>
    `;
  };
  const scan = async () => {
    const scanBtn = $<HTMLButtonElement>('d-scan');
    scanBtn.disabled = true;
    if (!shown.has('d-lan')) setHtml('d-lan', note(tr.loading));
    try {
      const list = await apiFetch<DiscoveredHost[]>('/api/discovery/lan');
      if (disposed) return;
      const others = list.filter((found) => found.host_id !== host.host_id);
      setHtml('d-lan', others.map(lanHtml).join('') || note(tr.noLanHosts));
    } catch (err) {
      if (!disposed) setHtml('d-lan', note(describeError(tr, err)));
    }
    scanBtn.disabled = false;
  };

  // --- Buttons ------------------------------------------------------------------------------------

  const answerRequest = (id: string, approved: boolean) =>
    change(
      () =>
        apiFetch('/api/devices/approve', {
          method: 'POST',
          body: JSON.stringify({ request_id: id, approved }),
        }),
      approved ? tr.approved : tr.denied,
    );

  const kick = async (id: string) => {
    const name = viewers.find((viewer) => viewer.session_id === id)?.device_name ?? '';
    const accepted = await openConfirmDialog(modalHost, {
      title: tr.kickViewer,
      message: fill(tr.kickViewerConfirm, { name }),
      confirmLabel: tr.kickViewer,
      cancelLabel: tr.cancel,
      danger: true,
    });
    if (accepted) await change(() => kickSession(id), tr.viewerKicked);
  };

  const revoke = async (id: string) => {
    const name = trusted.find((device) => device.device_id === id)?.name ?? '';
    const accepted = await openConfirmDialog(modalHost, {
      title: fill(tr.revokeTitle, { name }),
      message: id === ownId ? tr.revokeSelf : tr.revokeConfirm,
      confirmLabel: tr.revoke,
      cancelLabel: tr.cancel,
      danger: true,
    });
    if (!accepted) return;
    await change(() => apiFetch(`/api/devices/${encodeURIComponent(id)}`, { method: 'DELETE' }), tr.revoked);
  };

  const actions: Record<string, (id: string) => Promise<void>> = {
    approve: (id) => answerRequest(id, true),
    deny: (id) => answerRequest(id, false),
    grant: (id) => change(() => setSessionRole(id, 'controller', true), tr.roleUpdated),
    allow: (id) => change(() => setSessionRole(id, 'controller'), tr.roleUpdated),
    watch: (id) => change(() => setSessionRole(id, 'view_only'), tr.roleUpdated),
    kick,
    revoke,
  };
  container.onclick = async (e) => {
    const target = (e.target as HTMLElement).closest<HTMLButtonElement>('[data-act]');
    if (!target) return;
    target.disabled = true;
    await actions[target.dataset.act!](target.dataset.id!);
    target.disabled = false;
  };

  $('d-copy').onclick = async () => {
    const copied = code !== '' && (await copyText(code));
    showToast(copied ? tr.copied : tr.copyFailed, copied ? 'success' : 'error');
  };
  $('d-rotate').onclick = () =>
    void change(() => apiFetch('/api/devices/rotate-code', { method: 'POST' }), tr.codeRotated);
  $('d-scan').onclick = () => void scan();

  // --- Start --------------------------------------------------------------------------------------

  setHtml('d-code', codeTiles(''));
  setReadOnly(host.view_only === true || !host.permissions.allow_remote);
  void loadSessions();
  void loadDevices();
  void scan();
  const whenVisible = (work: () => Promise<void>) => () => {
    if (!document.hidden) void work();
  };
  const timers = [
    window.setInterval(whenVisible(loadSessions), SESSIONS_EVERY_MS),
    window.setInterval(whenVisible(loadDevices), DEVICES_EVERY_MS),
  ];

  return () => {
    disposed = true;
    container.onclick = null;
    timers.forEach((timer) => window.clearInterval(timer));
  };
}
