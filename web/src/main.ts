import './styles.css';
import {
  escapeHtml,
  fetchHostInfo,
  getSavedToken,
  HostInfo,
  pairWithCode,
  pollApproval,
  setSavedToken,
} from './api';
import { detectLang, Lang, setLang, t } from './i18n';
import { icon } from './icons';
import { showToast } from './toast';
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

function getEffectiveTheme(): 'dark' | 'light' {
  const saved = localStorage.getItem('link_theme') || 'auto';
  if (saved === 'dark' || saved === 'light') return saved;
  return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
}

function applyTheme(theme: string): void {
  localStorage.setItem('link_theme', theme);
  document.documentElement.setAttribute('data-theme', theme);
}

function toggleQuickTheme(): void {
  const next = getEffectiveTheme() === 'dark' ? 'light' : 'dark';
  applyTheme(next);
}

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

function formatPairingInput(raw: string): string {
  const digits = raw.replace(/\D/g, '').slice(0, 10);
  if (digits.length > 5) {
    return `${digits.slice(0, 5)}-${digits.slice(5)}`;
  }
  return digits;
}

function renderAuthGate(errorMsg = '') {
  if (cleanupCurrentView) {
    cleanupCurrentView();
    cleanupCurrentView = null;
  }
  const tr = t(lang);
  const savedName = localStorage.getItem('link_device_name') || navigator.platform || 'Browser Viewer';
  const isDark = getEffectiveTheme() === 'dark';

  app.innerHTML = `
    <header class="topbar">
      <div class="brand">
        <img src="./icon.svg" alt="">
        <span>${escapeHtml(tr.appName)}</span>
        <span class="badge violet">${escapeHtml(tr.studioBadge)}</span>
      </div>
      <div class="topbar-actions">
        <button type="button" class="btn sm icon-btn ghost" id="gate-theme" title="${escapeHtml(tr.theme)}" aria-label="${escapeHtml(tr.theme)}">
          ${icon(isDark ? 'sun' : 'moon', 16)}
        </button>
        <select id="gate-lang" style="width:auto;padding:5px 10px;font-size:12px" aria-label="${escapeHtml(tr.language)}">
          <option value="ko" ${lang === 'ko' ? 'selected' : ''}>한국어</option>
          <option value="en" ${lang === 'en' ? 'selected' : ''}>English</option>
          <option value="zh" ${lang === 'zh' ? 'selected' : ''}>简体中文</option>
        </select>
      </div>
    </header>
    <main class="auth-backdrop">
      <svg class="auth-bg-net" viewBox="0 0 1440 820" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
        <path class="net-ln" stroke="#f8b47e" d="M-60 220 C 320 150, 740 290, 1500 180"/>
        <path class="net-ln" stroke="#60a5fa" d="M-60 360 C 380 280, 780 430, 1500 320"/>
        <path class="net-ln" stroke="#cbd5e1" d="M-60 510 C 340 440, 820 570, 1500 470"/>
        <path class="net-ln" stroke="#2dd4bf" d="M-60 660 C 400 590, 840 710, 1500 610"/>
      </svg>
      <div class="auth-wrap">
        <div class="auth-hero">
          <div class="auth-logo-glow">
            <img src="./icon.svg" alt="">
          </div>
          <h1 style="margin:0;font-size:26px;letter-spacing:-0.02em">${escapeHtml(tr.pairTitle)}</h1>
          <p class="auth-tagline-bar">${escapeHtml(tr.tagline)}</p>
          <div class="auth-trust-strip">
            <span class="trust-pill">${icon('shield', 12)} ${escapeHtml(tr.trustEd25519)}</span>
            <span class="trust-pill cyan">${icon('sliders', 12)} ${escapeHtml(tr.trustControlIsland)}</span>
            <span class="trust-pill">${icon('monitor', 12)} ${escapeHtml(tr.trustHwCodec)}</span>
            <span class="trust-pill">${icon('globe', 12)} ${escapeHtml(tr.trustZeroCloud)}</span>
          </div>
        </div>
        <div class="auth-card">
          <p style="margin:0 0 16px;color:var(--muted);font-size:13px;text-align:center">${escapeHtml(tr.pairSubtitle)}</p>
          ${errorMsg ? `<div class="badge err" style="width:100%;justify-content:center;padding:8px 12px;margin-bottom:14px">${icon('alert', 14)} ${escapeHtml(errorMsg)}</div>` : ''}
          <form id="pair-form">
            <div class="field">
              <label for="pair-code">${icon('key', 13)} ${escapeHtml(tr.pairingCode)}</label>
              <input type="text" class="otp-code-input" id="pair-code" inputmode="numeric" autocomplete="one-time-code" maxlength="11" placeholder="${escapeHtml(tr.pairingPlaceholder)}" required>
            </div>
            <div class="field">
              <label for="pair-name">${icon('monitor', 13)} ${escapeHtml(tr.deviceName)}</label>
              <input type="text" id="pair-name" value="${escapeHtml(savedName)}" placeholder="${escapeHtml(tr.deviceNamePlaceholder)}" required>
            </div>
            <button type="submit" class="btn cta" style="width:100%">
              ${icon('shield', 16)} ${escapeHtml(tr.connectBtn)}
            </button>
          </form>
          <div id="pair-wait"></div>
        </div>
      </div>
    </main>
  `;

  (document.getElementById('gate-theme') as HTMLButtonElement).onclick = () => {
    toggleQuickTheme();
    renderAuthGate(errorMsg);
  };

  (document.getElementById('gate-lang') as HTMLSelectElement).onchange = (e) => {
    lang = (e.target as HTMLSelectElement).value as Lang;
    setLang(lang);
    renderAuthGate(errorMsg);
  };

  const codeInput = document.getElementById('pair-code') as HTMLInputElement;
  codeInput.addEventListener('input', () => {
    const formatted = formatPairingInput(codeInput.value);
    if (codeInput.value !== formatted) {
      codeInput.value = formatted;
    }
  });

  const form = document.getElementById('pair-form') as HTMLFormElement;
  const waitEl = document.getElementById('pair-wait') as HTMLElement;
  form.onsubmit = async (e) => {
    e.preventDefault();
    const code = codeInput.value;
    const name = (document.getElementById('pair-name') as HTMLInputElement).value.trim() || 'Viewer';
    localStorage.setItem('link_device_name', name);

    try {
      const res = await pairWithCode(code, name);
      if (res.status === 'approved' && res.token) {
        setSavedToken(res.token);
        hostInfo = res.host || (await fetchHostInfo());
        showToast(`${tr.connectedTo}: ${hostInfo.name}`, 'success');
        renderShell();
      } else if (res.status === 'pending' && res.request_id) {
        waitEl.innerHTML = `<div class="waiting-pill"><span class="waiting-spinner"></span><span>${escapeHtml(tr.waitingApproval)}</span></div>`;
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
        showToast(`${t(lang).connectedTo}: ${hostInfo.name}`, 'success');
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
  const isDark = getEffectiveTheme() === 'dark';

  app.innerHTML = `
    <header class="topbar">
      <div class="brand">
        <img src="./icon.svg" alt="">
        <div class="topbar-host-pill" title="${escapeHtml(hostInfo.name)}">
          <span class="live-dot"></span>
          <span>${escapeHtml(hostInfo.name)}</span>
        </div>
      </div>
      <nav class="nav-tabs" role="tablist">
        <button class="tab-btn ${activeTab === 'remote' ? 'active' : ''}" data-tab="remote">${icon('monitor', 15)}<span>${escapeHtml(tr.tabRemote)}</span></button>
        <button class="tab-btn ${activeTab === 'files' ? 'active' : ''}" data-tab="files">${icon('folder', 15)}<span>${escapeHtml(tr.tabFiles)}</span></button>
        <button class="tab-btn ${activeTab === 'video' ? 'active' : ''}" data-tab="video">${icon('video', 15)}<span>${escapeHtml(tr.tabVideo)}</span></button>
        <button class="tab-btn ${activeTab === 'devices' ? 'active' : ''}" data-tab="devices">${icon('users', 15)}<span>${escapeHtml(tr.tabDevices)}</span></button>
        <button class="tab-btn ${activeTab === 'settings' ? 'active' : ''}" data-tab="settings">${icon('settings', 15)}<span>${escapeHtml(tr.tabSettings)}</span></button>
      </nav>
      <div class="topbar-actions">
        <button type="button" class="btn sm icon-btn ghost" id="shell-theme" title="${escapeHtml(tr.theme)}" aria-label="${escapeHtml(tr.theme)}">
          ${icon(isDark ? 'sun' : 'moon', 16)}
        </button>
        <button type="button" class="btn sm icon-btn danger" id="logout-btn" title="${escapeHtml(tr.disconnect)}" aria-label="${escapeHtml(tr.disconnect)}">
          ${icon('power', 15)}
        </button>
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

  (document.getElementById('shell-theme') as HTMLButtonElement).onclick = () => {
    toggleQuickTheme();
    const themeBtn = document.getElementById('shell-theme');
    if (themeBtn) {
      themeBtn.innerHTML = icon(getEffectiveTheme() === 'dark' ? 'sun' : 'moon', 16);
    }
  };

  (document.getElementById('logout-btn') as HTMLButtonElement).onclick = () => {
    document.body.classList.remove('mobile-immersive');
    setSavedToken(null);
    hostInfo = null;
    renderAuthGate();
  };

  if (cleanupCurrentView) {
    cleanupCurrentView();
    cleanupCurrentView = null;
  }
  document.body.classList.remove('mobile-immersive');

  const root = document.getElementById('tab-root') as HTMLElement;
  if (activeTab === 'remote') {
    const h = mountRemoteView(root, hostInfo, lang, (nextTab) => {
      activeTab = nextTab;
      renderShell();
    });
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

bootstrap();
