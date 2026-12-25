import './styles.css';
import {
  escapeHtml,
  fetchHostInfo,
  getSavedToken,
  HostInfo,
  probeHost,
  setLoginRejectedHandler,
  setSavedToken,
} from './api';
import { installBack, onBack } from './back';
import { Gate } from './gate';
import { applyDocumentLang, detectLang, Lang, setLang, t, Translations } from './i18n';
import { icon, IconName } from './icons';
import { openConfirmDialog } from './modal';
import { initTheme, isDarkTheme, toggleTheme } from './theme';
import { mountDevicesView } from './views/devices';
import { mountFilesView } from './views/files';
import { mountRemoteView } from './views/remote';
import { mountSettingsView } from './views/settings';
import { mountVideoView } from './views/video';

export type Tab = 'remote' | 'files' | 'video' | 'devices' | 'settings';

const TABS: Array<{ id: Tab; icon: IconName; label: keyof Translations }> = [
  { id: 'remote', icon: 'monitor', label: 'tabRemote' },
  { id: 'files', icon: 'folder', label: 'tabFiles' },
  { id: 'video', icon: 'video', label: 'tabVideo' },
  { id: 'devices', icon: 'users', label: 'tabDevices' },
  { id: 'settings', icon: 'settings', label: 'tabSettings' },
];

const APP_NAME = 'Link Anything';

/** Pauses between the attempts to reach a PC that does not answer. */
const RETRY_DELAYS_MS = [1000, 2000, 4000, 8000, 15000];

let lang: Lang = detectLang();
let activeTab: Tab = 'remote';
let hostInfo: HostInfo | null = null;
let gate: Gate | null = null;
let cleanupView: (() => void) | null = null;
let loginRetry: number | null = null;
let loginAttempt = 0;
/** The code of the scanned link, in case the PC answers later and does not accept the login. */
let pendingCode: string | null = null;

const app = document.getElementById('app') as HTMLElement;

// --- Start and login -----------------------------------------------------------------------------

/**
 * Reads what a link brought along after `#`: a login from `--open`, or a code from the QR code. It is
 * removed from the address, so that it is not used again or passed on by accident.
 */
function takeLink(): { token: string | null; code: string | null } {
  const value = (name: string) => {
    const match = new RegExp(`[#&]${name}=([^&]*)`).exec(location.hash);
    return match ? decodeURIComponent(match[1]) : null;
  };
  const token = value('token');
  const code = value('pair');
  if (token !== null || code !== null) {
    history.replaceState(null, '', location.pathname + location.search);
  }
  return { token, code };
}

async function start(): Promise<void> {
  const link = takeLink();
  if (link.token) setSavedToken(link.token);
  if (getSavedToken()) await logIn(link.code);
  else showGate().begin(link.code);
}

function showGate(): Gate {
  stopLoginRetry();
  closeShell();
  gate ??= new Gate(app, lang, {
    onLang: useLang,
    onPaired: () => void logIn(null),
    onRetry: retryLogIn,
  });
  return gate;
}

/** Opens the app with the saved login. A PC that does not answer is tried again and again. */
async function logIn(scannedCode: string | null): Promise<void> {
  stopLoginRetry();
  showGate().showConnecting();
  const probe = await probeHost();
  if (!gate) return;
  if (probe.kind === 'unauthorized') {
    gate.begin(scannedCode, (tr) => tr.noticeLoginExpired);
  } else if (probe.kind === 'unreachable') {
    const delay = RETRY_DELAYS_MS[Math.min(loginAttempt++, RETRY_DELAYS_MS.length - 1)];
    gate.showOffline(performance.now() + delay);
    pendingCode = scannedCode;
    loginRetry = window.setTimeout(() => void logIn(scannedCode), delay);
  } else {
    loginAttempt = 0;
    gate.dispose();
    gate = null;
    openShell(probe.host);
  }
}

function stopLoginRetry(): void {
  if (loginRetry !== null) window.clearTimeout(loginRetry);
  loginRetry = null;
}

function retryLogIn(): void {
  loginAttempt = 0;
  void logIn(pendingCode);
}

/** The network or the page is back: do not wait for the next attempt. */
function onWake(): void {
  if (loginRetry !== null && document.visibilityState === 'visible') retryLogIn();
}

window.addEventListener('online', onWake);
window.addEventListener('pageshow', onWake);
document.addEventListener('visibilitychange', onWake);

// The apps open the page again with a new code while it is still there.
window.addEventListener('hashchange', () => {
  const link = takeLink();
  if (link.token) {
    setSavedToken(link.token);
    void logIn(null);
  } else if (link.code && !getSavedToken()) {
    showGate().begin(link.code);
  }
});

function onLoginRejected(notice: (tr: Translations) => string): void {
  if (hostInfo) showGate().begin(null, notice);
}

setLoginRejectedHandler(() => onLoginRejected((tr) => tr.noticeLoginExpired));

function useLang(next: Lang): void {
  lang = next;
  setLang(next);
  applyDocumentLang(next);
}

// --- App -----------------------------------------------------------------------------------------

function closeShell(): void {
  hostInfo = null;
  document.title = APP_NAME;
  cleanupView?.();
  cleanupView = null;
  app.classList.remove('remote-open');
}

function openShell(host: HostInfo): void {
  hostInfo = host;
  // The apps use the name for their list of PCs.
  document.title = `${host.name} – ${APP_NAME}`;
  renderShell();
}

function renderShell(): void {
  if (!hostInfo) return;
  const tr = t(lang);
  app.innerHTML = `
    <header class="topbar">
      <div class="brand">
        <img src="./icon.svg" alt="">
        <div class="topbar-host-pill" title="${escapeHtml(hostInfo.name)}">
          <span class="live-dot" id="shell-dot"></span>
          <span>${escapeHtml(hostInfo.name)}</span>
        </div>
      </div>
      <nav class="nav-tabs" aria-label="${escapeHtml(tr.mainMenu)}">
        ${TABS.map(
          (tab) =>
            `<button type="button" class="tab-btn" data-tab="${tab.id}">${icon(tab.icon, 16)}<span>${escapeHtml(tr[tab.label])}</span></button>`,
        ).join('')}
      </nav>
      <div class="topbar-actions">
        <button type="button" class="btn icon-btn ghost" id="shell-theme" title="${escapeHtml(tr.switchTheme)}" aria-label="${escapeHtml(tr.switchTheme)}"></button>
        <button type="button" class="btn icon-btn ghost" id="logout-btn" title="${escapeHtml(tr.disconnect)}" aria-label="${escapeHtml(tr.disconnect)}">
          ${icon('power', 17)}
        </button>
      </div>
    </header>
    <main id="tab-root" class="main-content"></main>
    <div id="shell-modal"></div>
  `;

  app.querySelectorAll<HTMLButtonElement>('[data-tab]').forEach((btn) => {
    btn.onclick = () => selectTab(btn.dataset.tab as Tab);
  });

  const themeBtn = document.getElementById('shell-theme') as HTMLButtonElement;
  const showThemeIcon = () => {
    themeBtn.innerHTML = icon(isDarkTheme() ? 'sun' : 'moon', 17);
  };
  showThemeIcon();
  themeBtn.onclick = () => {
    toggleTheme();
    showThemeIcon();
  };

  (document.getElementById('logout-btn') as HTMLButtonElement).onclick = async () => {
    const sure = await openConfirmDialog(document.getElementById('shell-modal') as HTMLElement, {
      title: tr.disconnectTitle,
      message: tr.disconnectMessage,
      confirmLabel: tr.disconnect,
      cancelLabel: tr.cancel,
      danger: true,
    });
    if (!sure) return;
    setSavedToken(null);
    showGate().begin(null);
  };

  mountTab();
}

function selectTab(tab: Tab): void {
  if (tab === activeTab) return;
  activeTab = tab;
  mountTab();
  void refreshHost();
}

/** What this device may do can have changed on the PC since the page was opened. */
async function refreshHost(): Promise<void> {
  const tab = activeTab;
  const before = hostInfo;
  const now = await fetchHostInfo().catch(() => null);
  if (!now || !before || hostInfo !== before) return;
  hostInfo = now;
  const changed =
    JSON.stringify(now.permissions) !== JSON.stringify(before.permissions) ||
    Boolean(now.view_only) !== Boolean(before.view_only);
  if (changed && tab === activeTab) mountTab();
}

function mountTab(): void {
  if (!hostInfo) return;
  cleanupView?.();
  cleanupView = null;
  app.classList.toggle('remote-open', activeTab === 'remote');
  app.querySelectorAll<HTMLButtonElement>('[data-tab]').forEach((btn) => {
    const active = btn.dataset.tab === activeTab;
    btn.classList.toggle('active', active);
    if (active) btn.setAttribute('aria-current', 'page');
    else btn.removeAttribute('aria-current');
  });

  const old = document.getElementById('tab-root') as HTMLElement;
  // A fresh element, so that nothing of the last view stays behind.
  const root = old.cloneNode(false) as HTMLElement;
  old.replaceWith(root);
  root.classList.toggle('remote-full', activeTab === 'remote');
  const dot = document.getElementById('shell-dot') as HTMLElement;
  dot.classList.remove('is-off');

  switch (activeTab) {
    case 'remote':
      cleanupView = mountRemoteView(root, hostInfo, lang, {
        onSwitchTab: selectTab,
        onLink: (live) => dot.classList.toggle('is-off', !live),
        onRefresh: () => void refreshHost(),
        onLoginRejected: (revoked) =>
          onLoginRejected((tr) => (revoked ? tr.noticeRevoked : tr.noticeLoginExpired)),
      });
      break;
    case 'files':
      cleanupView = mountFilesView(root, hostInfo, lang);
      break;
    case 'video':
      cleanupView = mountVideoView(root, hostInfo, lang);
      break;
    case 'devices':
      cleanupView = mountDevicesView(root, hostInfo, lang);
      break;
    case 'settings':
      cleanupView = mountSettingsView(
        root,
        hostInfo,
        lang,
        (newLang) => {
          useLang(newLang);
          renderShell();
        },
        (updated) => {
          hostInfo = updated;
        },
      );
      break;
  }
}

installBack(() => hostInfo !== null);
onBack(() => {
  if (!hostInfo || activeTab === 'remote') return false;
  selectTab('remote');
  return true;
});

initTheme();
applyDocumentLang(lang);
if ('serviceWorker' in navigator) {
  navigator.serviceWorker.register('./sw.js').catch(() => {});
}
void start();
