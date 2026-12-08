import './styles.css';
import {
  fetchHostInfo,
  getSavedToken,
  HostInfo,
  pairWithCode,
  pollApproval,
  setSavedToken,
} from './api';
import { detectLang, Lang, setLang, t } from './i18n';
import { mountDevicesView } from './views/devices';
import { mountFilesView } from './views/files';
import { mountRemoteView } from './views/remote';
import { mountSettingsView } from './views/settings';
import { mountVideoView } from './views/video';

type Tab = 'remote' | 'files' | 'video' | 'devices' | 'settings';

let lang: Lang = detectLang();
let activeTab: Tab = 'remote';
let hostInfo: HostInfo | null = null;
let cleanupCurrentView: (() => void) | null = null;

document.documentElement.setAttribute('data-theme', localStorage.getItem('link_theme') || 'auto');

if ('serviceWorker' in navigator) {
  navigator.serviceWorker.register('./sw.js').catch(() => {});
}

const app = document.getElementById('app') as HTMLElement;

async function bootstrap() {
  // Support automatic token hydration if launched via CLI `--open` URL fragment `#token=...`
  if (location.hash.startsWith('#token=')) {
    const tk = decodeURIComponent(location.hash.slice('#token='.length));
    if (tk) setSavedToken(tk);
    history.replaceState(null, '', location.pathname + location.search);
  }

  if (getSavedToken()) {
    try {
      hostInfo = await fetchHostInfo();
      renderShell();
      return;
    } catch {
      setSavedToken(null);
    }
  }
  renderAuthGate();
}

function renderAuthGate(errorMsg = '') {
  if (cleanupCurrentView) {
    cleanupCurrentView();
    cleanupCurrentView = null;
  }
  const tr = t(lang);
  const savedName = localStorage.getItem('link_device_name') || navigator.platform || 'Browser Viewer';

  app.innerHTML = `
    <header class="topbar">
      <div class="brand"><img src="./icon.svg" alt=""><span>${tr.appName}</span></div>
      <div class="topbar-actions">
        <select id="gate-lang" style="width:auto">
          <option value="ko" ${lang === 'ko' ? 'selected' : ''}>한국어</option>
          <option value="en" ${lang === 'en' ? 'selected' : ''}>English</option>
        </select>
      </div>
    </header>
    <main class="main-content">
      <div class="auth-wrap">
        <div class="card">
          <h1 style="margin:0 0 6px;font-size:22px">${tr.pairTitle}</h1>
          <p style="margin:0 0 16px;color:var(--muted);font-size:14px">${tr.pairSubtitle}</p>
          ${errorMsg ? `<p class="badge err" style="margin-bottom:12px">${escapeHtml(errorMsg)}</p>` : ''}
          <form id="pair-form">
            <div class="field">
              <label>${tr.pairingCode}</label>
              <input type="text" id="pair-code" inputmode="numeric" autocomplete="one-time-code" placeholder="${escapeHtml(tr.pairingPlaceholder)}" required>
            </div>
            <div class="field">
              <label>${tr.deviceName}</label>
              <input type="text" id="pair-name" value="${escapeHtml(savedName)}" placeholder="${escapeHtml(tr.deviceNamePlaceholder)}" required>
            </div>
            <button type="submit" class="btn primary" style="width:100%">${tr.connectBtn}</button>
          </form>
          <div id="pair-wait" style="margin-top:12px;color:var(--accent-2);font-size:13px"></div>
        </div>
      </div>
    </main>
  `;

  (document.getElementById('gate-lang') as HTMLSelectElement).onchange = (e) => {
    lang = (e.target as HTMLSelectElement).value as Lang;
    setLang(lang);
    renderAuthGate(errorMsg);
  };

  const form = document.getElementById('pair-form') as HTMLFormElement;
  const waitEl = document.getElementById('pair-wait') as HTMLElement;
  form.onsubmit = async (e) => {
    e.preventDefault();
    const code = (document.getElementById('pair-code') as HTMLInputElement).value;
    const name = (document.getElementById('pair-name') as HTMLInputElement).value.trim() || 'Viewer';
    localStorage.setItem('link_device_name', name);

    try {
      const res = await pairWithCode(code, name);
      if (res.status === 'approved' && res.token) {
        setSavedToken(res.token);
        hostInfo = res.host || (await fetchHostInfo());
        renderShell();
      } else if (res.status === 'pending' && res.request_id) {
        waitEl.textContent = tr.waitingApproval;
        pollLoop(res.request_id);
      }
    } catch (err) {
      renderAuthGate(err instanceof Error ? err.message : String(err));
    }
  };
}

async function pollLoop(requestId: string) {
  for (let i = 0; i < 60; i++) {
    await new Promise((r) => setTimeout(r, 1500));
    try {
      const st = await pollApproval(requestId);
      if (st.status === 'approved' && st.token) {
        setSavedToken(st.token);
        hostInfo = st.host || (await fetchHostInfo());
        renderShell();
        return;
      }
    } catch (err) {
      renderAuthGate(err instanceof Error ? err.message : String(err));
      return;
    }
  }
}

function renderShell() {
  if (!hostInfo) return;
  const tr = t(lang);

  app.innerHTML = `
    <header class="topbar">
      <div class="brand">
        <img src="./icon.svg" alt="">
        <span>${escapeHtml(hostInfo.name)}</span>
      </div>
      <nav class="nav-tabs">
        <button class="tab-btn ${activeTab === 'remote' ? 'active' : ''}" data-tab="remote">${tr.tabRemote}</button>
        <button class="tab-btn ${activeTab === 'files' ? 'active' : ''}" data-tab="files">${tr.tabFiles}</button>
        <button class="tab-btn ${activeTab === 'video' ? 'active' : ''}" data-tab="video">${tr.tabVideo}</button>
        <button class="tab-btn ${activeTab === 'devices' ? 'active' : ''}" data-tab="devices">${tr.tabDevices}</button>
        <button class="tab-btn ${activeTab === 'settings' ? 'active' : ''}" data-tab="settings">${tr.tabSettings}</button>
      </nav>
      <div class="topbar-actions">
        <button class="btn sm danger" id="logout-btn">${tr.disconnect}</button>
      </div>
    </header>
    <main id="tab-root" class="main-content ${activeTab === 'remote' ? 'remote-full' : ''}"></main>
  `;

  app.querySelectorAll<HTMLButtonElement>('[data-tab]').forEach((btn) => {
    btn.onclick = () => {
      activeTab = btn.dataset.tab as Tab;
      renderShell();
    };
  });

  (document.getElementById('logout-btn') as HTMLButtonElement).onclick = () => {
    setSavedToken(null);
    hostInfo = null;
    renderAuthGate();
  };

  if (cleanupCurrentView) {
    cleanupCurrentView();
    cleanupCurrentView = null;
  }

  const root = document.getElementById('tab-root') as HTMLElement;
  if (activeTab === 'remote') {
    const h = mountRemoteView(root, hostInfo, lang);
    cleanupCurrentView = h.dispose;
  } else if (activeTab === 'files') {
    cleanupCurrentView = mountFilesView(root, hostInfo, lang);
  } else if (activeTab === 'video') {
    cleanupCurrentView = mountVideoView(root, hostInfo, lang);
  } else if (activeTab === 'devices') {
    cleanupCurrentView = mountDevicesView(root, hostInfo, lang);
  } else if (activeTab === 'settings') {
    cleanupCurrentView = mountSettingsView(
      root,
      hostInfo,
      lang,
      (newLang) => {
        lang = newLang;
        renderShell();
      },
      (updated) => {
        hostInfo = updated;
      },
    );
  }
}

function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c] || c));
}

bootstrap();
