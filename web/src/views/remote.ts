import {
  apiFetch,
  DisplayInfo,
  escapeHtml,
  fetchRemoteDisplays,
  HostInfo,
  TransportMode,
} from '../api';
import { Lang, t } from '../i18n';
import { icon } from '../icons';
import { InputController, InputMode, ScaleMode } from '../input';
import { openTextDialog } from '../modal';
import {
  isWebCodecsH264Supported,
  RemoteStreamClient,
  SessionStateInfo,
  StreamStats,
} from '../rtc';
import { showToast } from '../toast';

export interface RemoteViewHandle {
  dispose: () => void;
}

const DEFAULT_SHORTCUTS = [
  'Esc',
  'Tab',
  'Ctrl+C',
  'Ctrl+V',
  'Alt+Tab',
  'Meta+D',
  'Up',
  'Down',
  'Left',
  'Right',
];

const QUALITY_PRESETS: Record<string, { fps: number; max_edge: number; bitrate_kbps: number }> = {
  auto: { fps: 60, max_edge: 1920, bitrate_kbps: 6000 },
  crisp: { fps: 60, max_edge: 3840, bitrate_kbps: 14000 },
  balanced: { fps: 30, max_edge: 1600, bitrate_kbps: 3500 },
  low: { fps: 20, max_edge: 1024, bitrate_kbps: 1000 },
};

function resolvePreferredDisplay(displays: DisplayInfo[], currentId?: string): string {
  if (currentId && displays.some((d) => d.id === currentId)) {
    return currentId;
  }
  const primary = displays.find((d) => d.primary);
  return primary?.id ?? displays[0]?.id ?? '';
}

function buildSparklineSvg(values: number[], color: string, maxFloor = 10): string {
  const w = 116;
  const h = 30;
  if (values.length < 2) {
    return `<svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}"><line x1="0" y1="${h - 4}" x2="${w}" y2="${h - 4}" stroke="rgba(255,255,255,0.12)" stroke-width="1.5" stroke-dasharray="3 3"/></svg>`;
  }
  const maxVal = Math.max(maxFloor, ...values);
  const step = w / Math.max(1, values.length - 1);
  const pts = values
    .map((v, i) => {
      const x = (i * step).toFixed(1);
      const y = (h - 3 - (Math.max(0, v) / maxVal) * (h - 6)).toFixed(1);
      return `${x},${y}`;
    })
    .join(' ');
  const areaPts = `0,${h} ${pts} ${w},${h}`;
  return `<svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none">
    <polygon points="${areaPts}" fill="${color}" fill-opacity="0.16"/>
    <polyline points="${pts}" fill="none" stroke="${color}" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>
  </svg>`;
}

export type RemoteSwitchableTab = 'remote' | 'files' | 'video' | 'devices' | 'settings';

export function mountRemoteView(
  container: HTMLElement,
  host: HostInfo,
  lang: Lang,
  onSwitchTab?: (tab: RemoteSwitchableTab) => void,
): RemoteViewHandle {
  const tr = t(lang);
  if (!host.permissions.allow_remote) {
    container.innerHTML = `<div class="card"><p>${escapeHtml(tr.remoteDisabled)}</p></div>`;
    return { dispose: () => {} };
  }

  let shortcuts: string[] = loadShortcuts();
  let audioOn = false;
  let modalOpen = false;
  let diagOpen = false;
  let mapOpen = false;
  let drawerOpen = false;
  let isFullscreen = false;
  let hudVisible = false;
  let hudPinned = false;
  let hudHovered = false;
  let hudDropdownOpen = false;
  let hudHideTimer: number | null = null;
  let currentDisplays: DisplayInfo[] = [...host.displays];
  let selectedDisplayId = resolvePreferredDisplay(currentDisplays);
  let lastStats: StreamStats | null = null;
  let lastSessionState: SessionStateInfo | null = null;
  let prevRole: string | null = null;
  const fpsHistory: number[] = [];
  const rttHistory: number[] = [];
  const suppressedKeyUpCodes = new Set<string>();

  const savedQuality = localStorage.getItem('link_default_quality') || 'auto';
  const initialQuality = QUALITY_PRESETS[savedQuality] ? savedQuality : 'auto';
  const isTouchDevice = 'ontouchstart' in window || navigator.maxTouchPoints > 0;
  const isMobileCompact = () =>
    isTouchDevice && (window.innerWidth <= 960 || window.innerHeight <= 540);
  let mobileImmersiveForcedOff = false;
  let mobileImmersive = isMobileCompact();
  let mobileSheetOpen = false;
  let pillDimTimer: number | null = null;
  const savedScale = localStorage.getItem('link_view_scale');
  let scaleMode: ScaleMode =
    savedScale === 'fill' || savedScale === 'stretch' || savedScale === 'fit' ? savedScale : 'fit';
  let kbComposing = false;
  let lastKbSpecialKeyAt = 0;

  const renderDisplayOptions = (displays: DisplayInfo[], activeId: string) =>
    displays
      .map(
        (d, idx) =>
          `<option value="${escapeHtml(d.id)}" ${d.id === activeId ? 'selected' : ''}>${idx + 1}. ${escapeHtml(d.name)} (${d.width}x${d.height})${d.primary ? ' *' : ''}</option>`,
      )
      .join('');

  const renderMonitorChipsHtml = (displays: DisplayInfo[], activeId: string) =>
    displays
      .map(
        (d, idx) =>
          `<button type="button" class="monitor-chip ${d.id === activeId ? 'active' : ''}" data-disp-chip="${escapeHtml(d.id)}" title="${escapeHtml(d.name)} (${d.width}x${d.height})">${idx + 1}</button>`,
      )
      .join('');

  container.innerHTML = `
    <div class="remote-shell" id="rm-shell">
      <div class="remote-toolbar" id="rm-toolbar">
        <div class="remote-toolbar-head">
          <span class="badge warn" id="rm-status">${escapeHtml(tr.statusConnecting)}</span>
          <button type="button" class="badge badge-btn" id="rm-stats" aria-expanded="false" title="${escapeHtml(tr.diagnosticsTitle)}">-- fps</button>
          <span class="badge" id="rm-lock-badge" style="display:none"></span>
          <button type="button" class="btn sm" id="rm-ctrl-btn" style="display:none"></button>
          <div class="remote-head-spacer"></div>
          <button type="button" class="btn sm mobile-only" id="rm-drawer-toggle" aria-expanded="false">${icon('sliders', 14)} ${escapeHtml(tr.controlsBtn)}</button>
          <button type="button" class="btn sm icon-btn mobile-only" id="rm-fs-mobile" title="${escapeHtml(tr.fullscreen)}" aria-label="${escapeHtml(tr.fullscreen)}">${icon('maximize', 14)}</button>
        </div>
        <div class="remote-controls-group" id="rm-controls-group">
          <div class="remote-display-wrap">
            <div class="monitor-chips" id="rm-disp-chips">${renderMonitorChipsHtml(currentDisplays, selectedDisplayId)}</div>
            <button type="button" class="btn sm icon-btn" id="rm-disp-map-btn" title="${escapeHtml(tr.monitorMap)}" aria-label="${escapeHtml(tr.monitorMap)}">${icon('multi-monitor', 14)}</button>
            <select id="rm-display" aria-label="${escapeHtml(tr.displayLabel)}">
              ${renderDisplayOptions(currentDisplays, selectedDisplayId)}
            </select>
            <button type="button" class="btn sm icon-btn" id="rm-refresh-disp" title="${escapeHtml(tr.refreshDisplays)}" aria-label="${escapeHtml(tr.refreshDisplays)}">${icon('refresh', 14)}</button>
          </div>
          <select id="rm-transport" aria-label="Transport">
            <option value="auto">${escapeHtml(tr.transportAuto)}</option>
            <option value="web-rtc">${escapeHtml(tr.transportWebrtc)}</option>
            <option value="ws-h264" id="rm-opt-wsh264">${escapeHtml(tr.transportWsH264)}</option>
            <option value="ws-tile">${escapeHtml(tr.transportWsTile)}</option>
            <option value="ws-mjpeg">${escapeHtml(tr.transportWsMjpeg)}</option>
          </select>
          <select id="rm-quality" aria-label="Quality">
            <option value="auto">${escapeHtml(tr.qualityAuto)}</option>
            <option value="crisp">${escapeHtml(tr.qualityCrisp)}</option>
            <option value="balanced">${escapeHtml(tr.qualityBalanced)}</option>
            <option value="low">${escapeHtml(tr.qualityLow)}</option>
          </select>
          <select id="rm-mode" aria-label="Input mode">
            <option value="trackpad">${escapeHtml(tr.modeTrackpad)}</option>
            <option value="direct">${escapeHtml(tr.modeDirect)}</option>
            <option value="mouse">${escapeHtml(tr.modeMouse)}</option>
          </select>
          <select id="rm-scale" aria-label="Screen scale">
            <option value="fit">Fit</option>
            <option value="fill">Fill</option>
            <option value="stretch">Stretch</option>
          </select>
          <button type="button" class="btn sm" id="rm-ime">${icon('globe', 13)} ${escapeHtml(tr.imeToggle)}</button>
          <button type="button" class="btn sm" id="rm-kb" title="${escapeHtml(tr.keyboardBtn)}">${icon('keyboard', 14)} ${escapeHtml(tr.keyboardBtn)}</button>
          <button type="button" class="btn sm" id="rm-clip" title="${escapeHtml(tr.clipboardBtn)}">${icon('clipboard', 14)} ${escapeHtml(tr.clipboardBtn)}</button>
          <button type="button" class="btn sm" id="rm-audio">${icon('volume-x', 14)} <span>${escapeHtml(tr.audioOff)}</span></button>
          <button type="button" class="btn sm desktop-only" id="rm-fs" title="${escapeHtml(tr.fullscreen)} (F11)">${icon('maximize', 14)} <span>${escapeHtml(tr.fullscreen)}</span></button>
          <button type="button" class="btn sm primary" id="rm-reconnect">${icon('refresh', 13)} ${escapeHtml(tr.reconnect)}</button>
        </div>
      </div>

      <div class="diag-popover" id="rm-diag-popover" style="display:none" role="dialog" aria-label="${escapeHtml(tr.diagnosticsTitle)}"></div>
      <div class="monitor-map-popover" id="rm-map-popover" style="display:none" role="dialog" aria-label="${escapeHtml(tr.monitorMap)}"></div>

      <button type="button" class="hud-grabber" id="rm-hud-grabber" aria-label="Show HUD">
        <span class="hud-grabber-bar"></span>
      </button>

      <div class="remote-hud" id="rm-hud" aria-hidden="true">
        <span class="badge warn" id="hud-status">${escapeHtml(tr.statusConnecting)}</span>
        <button type="button" class="badge badge-btn" id="hud-stats">-- fps</button>
        <div class="monitor-chips" id="hud-disp-chips">${renderMonitorChipsHtml(currentDisplays, selectedDisplayId)}</div>
        <button type="button" class="btn sm icon-btn" id="hud-disp-map-btn" title="${escapeHtml(tr.monitorMap)}" aria-label="${escapeHtml(tr.monitorMap)}">${icon('multi-monitor', 14)}</button>
        <select id="hud-display" aria-label="${escapeHtml(tr.displayLabel)}">
          ${renderDisplayOptions(currentDisplays, selectedDisplayId)}
        </select>
        <select id="hud-quality" aria-label="Quality">
          <option value="auto">${escapeHtml(tr.qualityAuto)}</option>
          <option value="crisp">${escapeHtml(tr.qualityCrisp)}</option>
          <option value="balanced">${escapeHtml(tr.qualityBalanced)}</option>
          <option value="low">${escapeHtml(tr.qualityLow)}</option>
        </select>
        <select id="hud-transport" aria-label="Transport">
          <option value="auto">${escapeHtml(tr.transportAuto)}</option>
          <option value="web-rtc">${escapeHtml(tr.transportWebrtc)}</option>
          <option value="ws-h264" id="hud-opt-wsh264">${escapeHtml(tr.transportWsH264)}</option>
          <option value="ws-tile">${escapeHtml(tr.transportWsTile)}</option>
          <option value="ws-mjpeg">${escapeHtml(tr.transportWsMjpeg)}</option>
        </select>
        <span class="badge" id="hud-lock-badge" style="display:none"></span>
        <button type="button" class="btn sm" id="hud-ctrl-btn" style="display:none"></button>
        <button type="button" class="btn sm icon-btn" id="hud-clip" title="${escapeHtml(tr.clipboardBtn)}" aria-label="${escapeHtml(tr.clipboardBtn)}">${icon('clipboard', 14)}</button>
        <button type="button" class="btn sm" id="hud-audio">${icon('volume-x', 14)} <span>${escapeHtml(tr.audioOff)}</span></button>
        <button type="button" class="btn sm icon-btn" id="hud-pin" title="${escapeHtml(tr.pinHud)}" aria-label="${escapeHtml(tr.pinHud)}">${icon('pin', 14)}</button>
        <button type="button" class="btn sm primary" id="hud-exit-fs">${icon('minimize', 14)} ${escapeHtml(tr.exitFullscreen)}</button>
      </div>

      <div class="mobile-pill" id="rm-mobile-pill" style="display:none">
        <span class="mp-dot warn" id="mp-dot"></span>
        <span class="mp-fps" id="mp-fps">--</span>
        <div class="monitor-chips mp-chips" id="mp-disp-chips" style="display:none">${renderMonitorChipsHtml(currentDisplays, selectedDisplayId)}</div>
        <button type="button" class="mp-btn mp-scale-btn" id="mp-scale" title="Scale: Fit / Fill / Stretch">Fit</button>
        <button type="button" class="mp-btn" id="mp-kb" title="${escapeHtml(tr.keyboardBtn)}" aria-label="${escapeHtml(tr.keyboardBtn)}">${icon('keyboard', 13)}</button>
        <button type="button" class="mp-btn" id="mp-menu" title="${escapeHtml(tr.controlsBtn)}" aria-label="${escapeHtml(tr.controlsBtn)}" aria-expanded="false">${icon('sliders', 13)}</button>
      </div>

      <div class="mobile-sheet" id="rm-mobile-sheet" style="display:none" role="dialog" aria-label="${escapeHtml(tr.controlsBtn)}">
        <div class="ms-head">
          <strong style="font-size:12.5px;display:inline-flex;align-items:center;gap:6px">${icon('monitor', 14)} ${escapeHtml(host.name)}</strong>
          <div style="display:flex;align-items:center;gap:6px">
            <button type="button" class="btn sm" id="ms-show-bar" title="${escapeHtml(tr.exitFullscreen)}">${icon('minimize', 13)}</button>
            <button type="button" class="btn sm icon-btn" id="ms-close" aria-label="${escapeHtml(tr.close)}">${icon('x', 14)}</button>
          </div>
        </div>
        <div class="ms-tabs" id="ms-tabs">
          <button type="button" class="btn sm primary" data-ms-tab="remote">${icon('monitor', 13)} ${escapeHtml(tr.tabRemote)}</button>
          <button type="button" class="btn sm" data-ms-tab="files">${icon('folder', 13)} ${escapeHtml(tr.tabFiles)}</button>
          <button type="button" class="btn sm" data-ms-tab="video">${icon('video', 13)} ${escapeHtml(tr.tabVideo)}</button>
          <button type="button" class="btn sm" data-ms-tab="devices">${icon('users', 13)} ${escapeHtml(tr.tabDevices)}</button>
          <button type="button" class="btn sm" data-ms-tab="settings">${icon('settings', 13)} ${escapeHtml(tr.tabSettings)}</button>
        </div>
        <div class="ms-row">
          <select id="ms-display" aria-label="${escapeHtml(tr.displayLabel)}">${renderDisplayOptions(currentDisplays, selectedDisplayId)}</select>
          <button type="button" class="btn sm icon-btn" id="ms-disp-map" title="${escapeHtml(tr.monitorMap)}" aria-label="${escapeHtml(tr.monitorMap)}">${icon('multi-monitor', 14)}</button>
          <button type="button" class="btn sm icon-btn" id="ms-refresh-disp" title="${escapeHtml(tr.refreshDisplays)}" aria-label="${escapeHtml(tr.refreshDisplays)}">${icon('refresh', 14)}</button>
        </div>
        <div class="ms-row">
          <select id="ms-mode" aria-label="Input mode">
            <option value="trackpad">${escapeHtml(tr.modeTrackpad)}</option>
            <option value="direct">${escapeHtml(tr.modeDirect)}</option>
            <option value="mouse">${escapeHtml(tr.modeMouse)}</option>
          </select>
          <select id="ms-scale" aria-label="Screen scale">
            <option value="fit">Fit</option>
            <option value="fill">Fill</option>
            <option value="stretch">Stretch</option>
          </select>
          <select id="ms-quality" aria-label="Quality">
            <option value="auto">${escapeHtml(tr.qualityAuto)}</option>
            <option value="crisp">${escapeHtml(tr.qualityCrisp)}</option>
            <option value="balanced">${escapeHtml(tr.qualityBalanced)}</option>
            <option value="low">${escapeHtml(tr.qualityLow)}</option>
          </select>
          <select id="ms-transport" aria-label="Transport">
            <option value="auto">${escapeHtml(tr.transportAuto)}</option>
            <option value="web-rtc">${escapeHtml(tr.transportWebrtc)}</option>
            <option value="ws-h264" id="ms-opt-wsh264">${escapeHtml(tr.transportWsH264)}</option>
            <option value="ws-tile">${escapeHtml(tr.transportWsTile)}</option>
            <option value="ws-mjpeg">${escapeHtml(tr.transportWsMjpeg)}</option>
          </select>
        </div>
        <div class="ms-actions">
          <button type="button" class="btn sm" id="ms-ime">${icon('globe', 13)} ${escapeHtml(tr.imeToggle)}</button>
          <button type="button" class="btn sm" id="ms-clip">${icon('clipboard', 13)} ${escapeHtml(tr.clipboardBtn)}</button>
          <button type="button" class="btn sm" id="ms-audio">${icon('volume-x', 13)} <span>${escapeHtml(tr.audioOff)}</span></button>
          <button type="button" class="btn sm primary" id="ms-reconnect">${icon('refresh', 13)} ${escapeHtml(tr.reconnect)}</button>
        </div>
        <div class="ms-shortcuts" id="ms-shortcuts"></div>
      </div>

      <div class="remote-stage" id="rm-stage">
        <video id="rm-video" autoplay playsinline muted></video>
        <canvas id="rm-canvas" style="display:none"></canvas>
        <div class="virtual-cursor" id="rm-cursor"></div>
      </div>

      <div class="shortcut-bar" id="rm-shortcuts"></div>
      <div class="remote-hint">${escapeHtml(tr.trackpadHint)}</div>
      <input class="hidden-kb-input" id="rm-kb-input" type="text" autocomplete="off" autocapitalize="off" spellcheck="false">
      <div id="rm-modal-host"></div>
    </div>
  `;

  const shell = container.querySelector('#rm-shell') as HTMLElement;
  const stage = container.querySelector('#rm-stage') as HTMLElement;
  const videoEl = container.querySelector('#rm-video') as HTMLVideoElement;
  const canvasEl = container.querySelector('#rm-canvas') as HTMLCanvasElement;
  const cursorEl = container.querySelector('#rm-cursor') as HTMLElement;
  const statusEl = container.querySelector('#rm-status') as HTMLElement;
  const statsEl = container.querySelector('#rm-stats') as HTMLButtonElement;
  const lockBadgeEl = container.querySelector('#rm-lock-badge') as HTMLElement;
  const ctrlBtnEl = container.querySelector('#rm-ctrl-btn') as HTMLButtonElement;
  const controlsGroupEl = container.querySelector('#rm-controls-group') as HTMLElement;
  const drawerToggleBtn = container.querySelector('#rm-drawer-toggle') as HTMLButtonElement;
  const shortcutBarEl = container.querySelector('#rm-shortcuts') as HTMLElement;
  const diagPopoverEl = container.querySelector('#rm-diag-popover') as HTMLElement;
  const mapPopoverEl = container.querySelector('#rm-map-popover') as HTMLElement;

  const dispChipsEl = container.querySelector('#rm-disp-chips') as HTMLElement;
  const hudDispChipsEl = container.querySelector('#hud-disp-chips') as HTMLElement;
  const mpDispChipsEl = container.querySelector('#mp-disp-chips') as HTMLElement;
  const mobilePillEl = container.querySelector('#rm-mobile-pill') as HTMLElement;
  const mpDotEl = container.querySelector('#mp-dot') as HTMLElement;
  const mpFpsEl = container.querySelector('#mp-fps') as HTMLElement;
  const mpScaleBtn = container.querySelector('#mp-scale') as HTMLButtonElement;
  const mpKbBtn = container.querySelector('#mp-kb') as HTMLButtonElement;
  const mpMenuBtn = container.querySelector('#mp-menu') as HTMLButtonElement;
  const mobileSheetEl = container.querySelector('#rm-mobile-sheet') as HTMLElement;
  const msDisplaySel = container.querySelector('#ms-display') as HTMLSelectElement;
  const msModeSel = container.querySelector('#ms-mode') as HTMLSelectElement;
  const msScaleSel = container.querySelector('#ms-scale') as HTMLSelectElement;
  const msQualitySel = container.querySelector('#ms-quality') as HTMLSelectElement;
  const msTransportSel = container.querySelector('#ms-transport') as HTMLSelectElement;
  const msAudioBtn = container.querySelector('#ms-audio') as HTMLButtonElement;
  const msShortcutsEl = container.querySelector('#ms-shortcuts') as HTMLElement;
  const dispMapBtn = container.querySelector('#rm-disp-map-btn') as HTMLButtonElement;
  const hudDispMapBtn = container.querySelector('#hud-disp-map-btn') as HTMLButtonElement;
  const displaySel = container.querySelector('#rm-display') as HTMLSelectElement;
  const refreshDispBtn = container.querySelector('#rm-refresh-disp') as HTMLButtonElement;
  const transportSel = container.querySelector('#rm-transport') as HTMLSelectElement;
  const qualitySel = container.querySelector('#rm-quality') as HTMLSelectElement;
  const modeSel = container.querySelector('#rm-mode') as HTMLSelectElement;
  const scaleSel = container.querySelector('#rm-scale') as HTMLSelectElement;
  const audioBtn = container.querySelector('#rm-audio') as HTMLButtonElement;
  const fsBtn = container.querySelector('#rm-fs') as HTMLButtonElement;
  const fsMobileBtn = container.querySelector('#rm-fs-mobile') as HTMLButtonElement;
  const kbInput = container.querySelector('#rm-kb-input') as HTMLInputElement;
  const modalHost = container.querySelector('#rm-modal-host') as HTMLElement;

  // HUD elements
  const hudEl = container.querySelector('#rm-hud') as HTMLElement;
  const hudGrabberEl = container.querySelector('#rm-hud-grabber') as HTMLButtonElement;
  const hudStatusEl = container.querySelector('#hud-status') as HTMLElement;
  const hudStatsEl = container.querySelector('#hud-stats') as HTMLButtonElement;
  const hudDisplaySel = container.querySelector('#hud-display') as HTMLSelectElement;
  const hudQualitySel = container.querySelector('#hud-quality') as HTMLSelectElement;
  const hudTransportSel = container.querySelector('#hud-transport') as HTMLSelectElement;
  const hudLockBadgeEl = container.querySelector('#hud-lock-badge') as HTMLElement;
  const hudCtrlBtnEl = container.querySelector('#hud-ctrl-btn') as HTMLButtonElement;
  const hudAudioBtn = container.querySelector('#hud-audio') as HTMLButtonElement;
  const hudPinBtn = container.querySelector('#hud-pin') as HTMLButtonElement;

  qualitySel.value = initialQuality;
  hudQualitySel.value = initialQuality;
  msQualitySel.value = initialQuality;
  modeSel.value = isTouchDevice ? 'trackpad' : 'mouse';
  msModeSel.value = modeSel.value;

  const schedulePillDim = () => {
    if (pillDimTimer !== null) {
      window.clearTimeout(pillDimTimer);
      pillDimTimer = null;
    }
    mobilePillEl.classList.remove('is-dimmed');
    if (!mobileImmersive || mobileSheetOpen) return;
    pillDimTimer = window.setTimeout(() => {
      mobilePillEl.classList.add('is-dimmed');
    }, 2500);
  };

  const applyMobileImmersive = (active: boolean) => {
    mobileImmersive = active;
    document.body.classList.toggle('mobile-immersive', active);
    shell.classList.toggle('is-mobile-immersive', active);
    mobilePillEl.style.display = active && !isFullscreen ? 'inline-flex' : 'none';
    if (!active) {
      mobileSheetOpen = false;
      mobileSheetEl.style.display = 'none';
      mpMenuBtn.setAttribute('aria-expanded', 'false');
    }
    schedulePillDim();
  };
  applyMobileImmersive(mobileImmersive);

  const onViewportResize = () => {
    if (!mobileImmersiveForcedOff) {
      applyMobileImmersive(isMobileCompact());
    }
  };
  window.addEventListener('resize', onViewportResize);
  window.addEventListener('orientationchange', onViewportResize);

  // Gate WsH264 option cleanly on secure-context WebCodecs availability
  isWebCodecsH264Supported().then((supported) => {
    const optMain = container.querySelector('#rm-opt-wsh264') as HTMLOptionElement | null;
    const optHud = container.querySelector('#hud-opt-wsh264') as HTMLOptionElement | null;
    const optMs = container.querySelector('#ms-opt-wsh264') as HTMLOptionElement | null;
    if (!supported) {
      [optMain, optHud, optMs].forEach((opt) => {
        if (opt) {
          opt.disabled = true;
          opt.textContent = tr.transportWsH264SecureNote;
        }
      });
    }
  });

  const renderMonitorMap = () => {
    if (!mapOpen) {
      mapPopoverEl.style.display = 'none';
      return;
    }
    mapPopoverEl.style.display = 'block';
    const displays = currentDisplays;
    if (displays.length === 0) {
      mapPopoverEl.innerHTML = `<div class="row" style="justify-content:space-between"><strong>${escapeHtml(tr.monitorMap)}</strong><button type="button" class="btn sm icon-btn" id="map-close">${icon('x', 14)}</button></div>`;
      (mapPopoverEl.querySelector('#map-close') as HTMLButtonElement).onclick = () => {
        mapOpen = false;
        renderMonitorMap();
      };
      return;
    }

    const minX = Math.min(...displays.map((d) => d.x));
    const minY = Math.min(...displays.map((d) => d.y));
    const maxX = Math.max(...displays.map((d) => d.x + d.width));
    const maxY = Math.max(...displays.map((d) => d.y + d.height));
    const totalW = Math.max(1, maxX - minX);
    const totalH = Math.max(1, maxY - minY);

    const nodesHtml = displays
      .map((d, idx) => {
        const leftPct = 6 + ((d.x - minX) / totalW) * 88;
        const topPct = 10 + ((d.y - minY) / totalH) * 80;
        const widthPct = Math.max(16, (d.width / totalW) * 86);
        const heightPct = Math.max(24, (d.height / totalH) * 76);
        return `
          <button type="button" class="monitor-map-node ${d.id === selectedDisplayId ? 'active' : ''}" data-map-disp="${escapeHtml(d.id)}" style="left:${leftPct.toFixed(1)}%;top:${topPct.toFixed(1)}%;width:${widthPct.toFixed(1)}%;height:${heightPct.toFixed(1)}%">
            <span>${idx + 1}${d.primary ? ' ★' : ''}</span>
            <small>${d.width}×${d.height}</small>
          </button>
        `;
      })
      .join('');

    mapPopoverEl.innerHTML = `
      <div class="row" style="justify-content:space-between">
        <strong style="font-size:13px;display:inline-flex;align-items:center;gap:6px">${icon('multi-monitor', 15)} ${escapeHtml(tr.monitorMap)}</strong>
        <button type="button" class="btn sm icon-btn" id="map-close" aria-label="${escapeHtml(tr.close)}">${icon('x', 14)}</button>
      </div>
      <div class="monitor-map-canvas">${nodesHtml}</div>
    `;
    (mapPopoverEl.querySelector('#map-close') as HTMLButtonElement).onclick = () => {
      mapOpen = false;
      renderMonitorMap();
    };
    mapPopoverEl.querySelectorAll<HTMLButtonElement>('[data-map-disp]').forEach((btn) => {
      btn.onclick = () => {
        const id = btn.dataset.mapDisp || '';
        if (id) onDisplayChange(id);
        mapOpen = false;
        renderMonitorMap();
      };
    });
  };

  const syncMonitorChips = () => {
    const html = renderMonitorChipsHtml(currentDisplays, selectedDisplayId);
    dispChipsEl.innerHTML = html;
    hudDispChipsEl.innerHTML = html;
    mpDispChipsEl.innerHTML = html;
    mpDispChipsEl.style.display = currentDisplays.length > 1 ? 'inline-flex' : 'none';
    [dispChipsEl, hudDispChipsEl, mpDispChipsEl].forEach((wrap) => {
      wrap.querySelectorAll<HTMLButtonElement>('[data-disp-chip]').forEach((btn) => {
        btn.onclick = () => {
          const id = btn.dataset.dispChip || '';
          if (id) onDisplayChange(id);
          schedulePillDim();
        };
      });
    });
    if (mapOpen) renderMonitorMap();
  };

  const renderDiagnostics = () => {
    if (!diagOpen) {
      diagPopoverEl.style.display = 'none';
      statsEl.setAttribute('aria-expanded', 'false');
      return;
    }
    statsEl.setAttribute('aria-expanded', 'true');
    diagPopoverEl.style.display = 'block';
    const st = lastStats;
    const ss = lastSessionState;
    const encoderLabel = st?.encoder_backend || ss?.encoder_backend || '-';
    const isHw =
      encoderLabel.includes('nvenc') ||
      encoderLabel.includes('qsv') ||
      encoderLabel.includes('amf') ||
      encoderLabel.includes('vaapi') ||
      encoderLabel.includes('videotoolbox') ||
      encoderLabel.includes('mf');
    const encBadge =
      encoderLabel === '-'
        ? '-'
        : `${escapeHtml(encoderLabel)} (${isHw ? 'HW' : 'SW'})`;

    const curFps = st ? `${Math.round(st.fps)} fps` : '--';
    const curRtt = st?.rtt_ms != null ? `${st.rtt_ms} ms` : '--';

    diagPopoverEl.innerHTML = `
      <div class="row" style="justify-content:space-between;margin-bottom:10px">
        <strong style="font-size:13px">${escapeHtml(tr.diagnosticsTitle)}</strong>
        <button type="button" class="btn sm icon-btn" id="diag-close" aria-label="${escapeHtml(tr.close)}">${icon('x', 14)}</button>
      </div>
      <div class="sparkline-row">
        <div class="sparkline-box">
          <div class="sparkline-head"><span>${escapeHtml(tr.fpsHistory)}</span><strong>${curFps}</strong></div>
          ${buildSparklineSvg(fpsHistory, '#38bdf8', 60)}
        </div>
        <div class="sparkline-box">
          <div class="sparkline-head"><span>${escapeHtml(tr.rttHistory)}</span><strong>${curRtt}</strong></div>
          ${buildSparklineSvg(rttHistory, '#a855f7', 50)}
        </div>
      </div>
      <div class="diag-grid">
        <span>${escapeHtml(tr.diagTransport)}</span><strong>${escapeHtml(st?.transport || client.getActiveTransportLabel())}</strong>
        <span>${escapeHtml(tr.diagCodec)}</span><strong>${escapeHtml(st?.codec || '-')}</strong>
        <span>${escapeHtml(tr.diagEncoder)}</span><strong>${encBadge}</strong>
        <span>${escapeHtml(tr.diagCapture)}</span><strong>${escapeHtml(ss?.capture_backend || host.capabilities.capture_backend)}</strong>
        <span>${escapeHtml(tr.diagResolution)}</span><strong>${st ? `${st.width}×${st.height} · ${Math.round(st.fps)} fps` : '-'}</strong>
        <span>${escapeHtml(tr.diagBitrate)}</span><strong>${st ? `${st.bitrate_kbps} kbps` : '-'}</strong>
        <span>${escapeHtml(tr.diagRtt)}</span><strong>${st?.rtt_ms != null ? `${st.rtt_ms} ms` : '-'}</strong>
        <span>${escapeHtml(tr.diagDropped)}</span><strong>${st ? String(st.dropped_frames) : '0'}</strong>
        <span>${escapeHtml(tr.diagEncodeMs)}</span><strong>${st?.encode_ms != null ? `${st.encode_ms.toFixed(1)} ms` : '-'}</strong>
      </div>
    `;
    (diagPopoverEl.querySelector('#diag-close') as HTMLButtonElement).onclick = () => {
      diagOpen = false;
      renderDiagnostics();
    };
  };

  let inputCtrl: InputController;

  const updateLockUi = (state: SessionStateInfo | null) => {
    lastSessionState = state;
    if (!state) {
      lockBadgeEl.style.display = 'none';
      ctrlBtnEl.style.display = 'none';
      hudLockBadgeEl.style.display = 'none';
      hudCtrlBtnEl.style.display = 'none';
      inputCtrl.setEnabled(true);
      return;
    }

    if (prevRole !== null && prevRole !== state.role) {
      showToast(
        `${tr.roleUpdated}: ${state.role === 'view_only' ? tr.roleViewOnly : tr.roleController}`,
        'info',
      );
    }
    prevRole = state.role;

    const isViewOnly = state.role === 'view_only';
    const hasLock =
      state.policy !== 'single_lock' || state.lock_holder === state.session_id;
    const canControl = !isViewOnly && hasLock;
    inputCtrl.setEnabled(canControl);

    let badgeText = tr.roleController;
    let badgeClass = 'badge ok';
    let badgeIcon = icon('unlock', 12);
    if (isViewOnly) {
      badgeText = tr.roleViewOnly;
      badgeClass = 'badge warn';
      badgeIcon = icon('lock', 12);
    } else if (state.policy === 'single_lock') {
      if (hasLock) {
        badgeText = tr.inputLockYou;
        badgeClass = 'badge ok';
        badgeIcon = icon('unlock', 12);
      } else {
        badgeText = tr.inputLockOther;
        badgeClass = 'badge warn';
        badgeIcon = icon('lock', 12);
      }
    } else if (state.policy === 'host_priority') {
      badgeText = tr.inputHostPriority;
      badgeClass = 'badge';
      badgeIcon = icon('shield', 12);
    }

    const badgeHtml = `${badgeIcon} ${escapeHtml(badgeText)}`;
    lockBadgeEl.className = badgeClass;
    lockBadgeEl.innerHTML = badgeHtml;
    lockBadgeEl.style.display = 'inline-flex';
    hudLockBadgeEl.className = badgeClass;
    hudLockBadgeEl.innerHTML = badgeHtml;
    hudLockBadgeEl.style.display = 'inline-flex';

    const showCtrlBtn = !isViewOnly && state.policy === 'single_lock';
    if (showCtrlBtn) {
      const btnText = hasLock ? tr.releaseControl : tr.requestControl;
      ctrlBtnEl.textContent = btnText;
      ctrlBtnEl.className = hasLock ? 'btn sm' : 'btn sm primary';
      ctrlBtnEl.style.display = 'inline-flex';
      hudCtrlBtnEl.textContent = btnText;
      hudCtrlBtnEl.className = hasLock ? 'btn sm' : 'btn sm primary';
      hudCtrlBtnEl.style.display = 'inline-flex';
    } else {
      ctrlBtnEl.style.display = 'none';
      hudCtrlBtnEl.style.display = 'none';
    }
  };

  const applyDisplaysList = (displays: DisplayInfo[], notifyHostIfChanged: boolean) => {
    currentDisplays = displays;
    const prevId = selectedDisplayId;
    const nextId = resolvePreferredDisplay(displays, selectedDisplayId);
    selectedDisplayId = nextId;

    const optsHtml = renderDisplayOptions(displays, nextId);
    displaySel.innerHTML = optsHtml;
    hudDisplaySel.innerHTML = optsHtml;
    msDisplaySel.innerHTML = optsHtml;
    if (nextId) {
      displaySel.value = nextId;
      hudDisplaySel.value = nextId;
      msDisplaySel.value = nextId;
    }
    syncMonitorChips();

    inputCtrl.setDisplayId(nextId || undefined);
    client.setInitialDisplay(nextId || undefined);
    if (notifyHostIfChanged && nextId && nextId !== prevId) {
      client.sendControl({ type: 'select_display', id: nextId });
    }
  };

  const client = new RemoteStreamClient(videoEl, canvasEl, {
    onState: (st, detail) => {
      const cls = 'badge ' + (st === 'connected' ? 'ok' : st === 'disconnected' ? 'err' : 'warn');
      const label =
        st === 'connected'
          ? tr.statusConnected
          : st === 'fallback'
            ? tr.statusFallback
            : st === 'connecting'
              ? tr.statusConnecting
              : tr.statusDisconnected;
      const text = detail ? `${label} (${detail})` : label;
      statusEl.className = cls;
      statusEl.textContent = text;
      hudStatusEl.className = cls;
      hudStatusEl.textContent = text;
      mpDotEl.className = 'mp-dot ' + (st === 'connected' ? 'ok' : st === 'disconnected' ? 'err' : 'warn');

      if ((st === 'connected' || st === 'fallback') && initialQuality !== 'auto') {
        const cfg = QUALITY_PRESETS[qualitySel.value] || QUALITY_PRESETS.auto;
        client.sendControl({ type: 'set_quality', preset: qualitySel.value, ...cfg });
      }
    },
    onStats: (stats: StreamStats) => {
      lastStats = stats;
      fpsHistory.push(stats.fps);
      if (fpsHistory.length > 40) fpsHistory.shift();
      const effRtt = stats.input_rtt_ms ?? stats.rtt_ms;
      if (effRtt != null) {
        rttHistory.push(effRtt);
        if (rttHistory.length > 40) rttHistory.shift();
      }
      const rtt = effRtt !== undefined && effRtt !== null ? ` · ${effRtt}ms` : '';
      const enc =
        stats.encode_ms !== undefined && stats.encode_ms !== null
          ? ` · enc ${stats.encode_ms.toFixed(1)}ms`
          : '';
      const text = `${stats.width}×${stats.height} · ${Math.round(stats.fps)} fps · ${stats.bitrate_kbps} kbps${rtt}${enc}`;
      statsEl.textContent = text;
      hudStatsEl.textContent = text;
      mpFpsEl.textContent =
        effRtt !== undefined && effRtt !== null
          ? `${Math.round(stats.fps)}fps ${effRtt}ms`
          : `${Math.round(stats.fps)}fps`;
      if (diagOpen) renderDiagnostics();
    },
    onClipboard: (text: string) => {
      const ta = modalHost.querySelector('#clip-text') as HTMLTextAreaElement | null;
      if (ta) {
        // Explicit fetch from the clipboard modal.
        ta.value = text;
        showToast(tr.clipboardSynced, 'success');
      }
      // Copy auto-sync: an empty readback (image selection / clipboard disabled) must not wipe
      // the local clipboard, and a toast per Ctrl+C would be noise.
      if (text) navigator.clipboard?.writeText(text).catch(() => {});
    },
    onDisplays: (displays) => {
      applyDisplaysList(displays, true);
    },
    onDisplaySelected: (sel) => {
      if (!sel.id) return;
      selectedDisplayId = sel.id;
      if (currentDisplays.some((d) => d.id === sel.id)) {
        displaySel.value = sel.id;
        hudDisplaySel.value = sel.id;
        msDisplaySel.value = sel.id;
      }
      syncMonitorChips();
      inputCtrl.setDisplayId(sel.id);
      client.setInitialDisplay(sel.id);
    },
    onSessionState: (state) => {
      if (currentDisplays.length === 0) {
        fetchRemoteDisplays()
          .then((fresh) => {
            if (fresh.length > 0) applyDisplaysList(fresh, false);
          })
          .catch(() => {});
      }
      if (state.active_display && currentDisplays.some((d) => d.id === state.active_display)) {
        selectedDisplayId = state.active_display;
        displaySel.value = state.active_display;
        hudDisplaySel.value = state.active_display;
        msDisplaySel.value = state.active_display;
        syncMonitorChips();
        inputCtrl.setDisplayId(state.active_display);
      }
      updateLockUi(state);
      if (diagOpen) renderDiagnostics();
    },
  });

  inputCtrl = new InputController(
    stage,
    () => (videoEl.style.display !== 'none' ? videoEl : canvasEl),
    cursorEl,
    client.sendControl,
  );
  inputCtrl.setMode(modeSel.value as InputMode);
  inputCtrl.setSensitivity(Number(localStorage.getItem('link_trackpad_speed') || '1.4'));
  inputCtrl.setDisplayId(selectedDisplayId || undefined);
  client.setInitialDisplay(selectedDisplayId || undefined);

  const scaleLabel = (m: ScaleMode) => (m === 'fill' ? 'Fill' : m === 'stretch' ? '100%' : 'Fit');
  const applyScaleMode = (next: ScaleMode) => {
    scaleMode = next;
    localStorage.setItem('link_view_scale', next);
    stage.classList.remove('scale-fit', 'scale-fill', 'scale-stretch');
    stage.classList.add(`scale-${next}`);
    scaleSel.value = next;
    msScaleSel.value = next;
    mpScaleBtn.textContent = scaleLabel(next);
    inputCtrl.setScaleMode(next);
    inputCtrl.resetZoom();
  };
  applyScaleMode(scaleMode);
  scaleSel.onchange = () => applyScaleMode(scaleSel.value as ScaleMode);
  msScaleSel.onchange = () => applyScaleMode(msScaleSel.value as ScaleMode);
  mpScaleBtn.onclick = () => {
    const order: ScaleMode[] = ['fit', 'fill', 'stretch'];
    const next = order[(order.indexOf(scaleMode) + 1) % order.length];
    applyScaleMode(next);
    schedulePillDim();
  };

  const renderShortcuts = () => {
    const scButtons = shortcuts
      .map((sc) => `<button type="button" class="btn sm" data-sc="${escapeHtml(sc)}">${escapeHtml(sc)}</button>`)
      .join('');
    shortcutBarEl.innerHTML =
      scButtons + `<button type="button" class="btn sm" id="rm-add-sc">${icon('plus', 13)} ${escapeHtml(tr.shortcutAdd.replace(/^\+\s*/, ''))}</button>`;
    msShortcutsEl.innerHTML = scButtons;

    [shortcutBarEl, msShortcutsEl].forEach((bar) => {
      bar.querySelectorAll<HTMLButtonElement>('[data-sc]').forEach((btn) => {
        btn.onclick = () => inputCtrl.sendShortcut(btn.dataset.sc || '');
      });
    });
    const addBtn = shortcutBarEl.querySelector('#rm-add-sc') as HTMLButtonElement | null;
    if (addBtn) {
      addBtn.onclick = async () => {
        modalOpen = true;
        const combo = await openTextDialog(modalHost, {
          title: tr.shortcutModalTitle,
          label: tr.shortcutCustomPrompt,
          placeholder: tr.shortcutPlaceholder,
          confirmLabel: tr.confirm,
          cancelLabel: tr.cancel,
        });
        modalOpen = false;
        if (combo && combo.trim()) {
          shortcuts.push(combo.trim());
          localStorage.setItem('link_shortcuts', JSON.stringify(shortcuts));
          renderShortcuts();
        }
      };
    }
  };
  renderShortcuts();

  const onDisplayChange = (id: string) => {
    selectedDisplayId = id;
    displaySel.value = id;
    hudDisplaySel.value = id;
    msDisplaySel.value = id;
    syncMonitorChips();
    inputCtrl.setDisplayId(id);
    client.setInitialDisplay(id);
    client.sendControl({ type: 'select_display', id });
    const disp = currentDisplays.find((d) => d.id === id);
    showToast(`${tr.displaySwitched}: ${disp ? disp.name : id}`, 'info');
  };
  displaySel.onchange = () => onDisplayChange(displaySel.value);
  hudDisplaySel.onchange = () => onDisplayChange(hudDisplaySel.value);
  msDisplaySel.onchange = () => onDisplayChange(msDisplaySel.value);
  syncMonitorChips();

  const toggleMap = () => {
    mapOpen = !mapOpen;
    if (mapOpen) {
      diagOpen = false;
      renderDiagnostics();
    }
    renderMonitorMap();
  };
  dispMapBtn.onclick = toggleMap;
  hudDispMapBtn.onclick = toggleMap;

  refreshDispBtn.onclick = async () => {
    refreshDispBtn.disabled = true;
    try {
      const fresh = await fetchRemoteDisplays();
      if (fresh.length > 0) {
        applyDisplaysList(fresh, true);
      }
    } catch {
      // ignore transient error
    } finally {
      refreshDispBtn.disabled = false;
    }
  };

  const onTransportChange = (mode: TransportMode) => {
    transportSel.value = mode;
    hudTransportSel.value = mode;
    msTransportSel.value = mode;
    client.connect(mode, selectedDisplayId || undefined);
  };
  transportSel.onchange = () => onTransportChange(transportSel.value as TransportMode);
  hudTransportSel.onchange = () => onTransportChange(hudTransportSel.value as TransportMode);
  msTransportSel.onchange = () => onTransportChange(msTransportSel.value as TransportMode);

  const onQualityChange = (preset: string) => {
    qualitySel.value = preset;
    hudQualitySel.value = preset;
    msQualitySel.value = preset;
    const cfg = QUALITY_PRESETS[preset] || QUALITY_PRESETS.auto;
    client.sendControl({ type: 'set_quality', preset, ...cfg });
  };
  qualitySel.onchange = () => onQualityChange(qualitySel.value);
  hudQualitySel.onchange = () => onQualityChange(hudQualitySel.value);
  msQualitySel.onchange = () => onQualityChange(msQualitySel.value);

  const onModeChange = (mode: InputMode) => {
    modeSel.value = mode;
    msModeSel.value = mode;
    inputCtrl.setMode(mode);
  };
  modeSel.onchange = () => onModeChange(modeSel.value as InputMode);
  msModeSel.onchange = () => onModeChange(msModeSel.value as InputMode);

  const toggleControlLock = () => {
    if (!lastSessionState || lastSessionState.policy !== 'single_lock') return;
    const hasLock = lastSessionState.lock_holder === lastSessionState.session_id;
    client.sendControl({
      type: hasLock ? 'release_input_control' : 'request_input_control',
    });
  };
  ctrlBtnEl.onclick = toggleControlLock;
  hudCtrlBtnEl.onclick = toggleControlLock;

  const toggleDiag = () => {
    diagOpen = !diagOpen;
    if (diagOpen) {
      mapOpen = false;
      renderMonitorMap();
    }
    renderDiagnostics();
  };
  statsEl.onclick = toggleDiag;
  hudStatsEl.onclick = toggleDiag;

  drawerToggleBtn.onclick = () => {
    drawerOpen = !drawerOpen;
    controlsGroupEl.classList.toggle('is-open', drawerOpen);
    shortcutBarEl.classList.toggle('is-open', drawerOpen);
    drawerToggleBtn.setAttribute('aria-expanded', drawerOpen ? 'true' : 'false');
    drawerToggleBtn.classList.toggle('primary', drawerOpen);
  };

  (container.querySelector('#rm-ime') as HTMLButtonElement).onclick = () => {
    client.sendControl({ type: 'toggle_ime' });
  };

  const toggleSoftKeyboard = () => {
    if (document.activeElement === kbInput) {
      kbInput.blur();
    } else {
      kbInput.focus({ preventScroll: true });
    }
  };

  (container.querySelector('#rm-kb') as HTMLButtonElement).onclick = toggleSoftKeyboard;

  const sendSpecialKey = (code: string) => {
    const emptyMods = { ctrl: false, alt: false, shift: false, meta: false };
    client.sendControl({ type: 'input', kind: 'key', code, key: code, down: true, modifiers: emptyMods });
    client.sendControl({ type: 'input', kind: 'key', code, key: code, down: false, modifiers: emptyMods });
  };

  kbInput.addEventListener('compositionstart', () => {
    kbComposing = true;
  });
  kbInput.addEventListener('compositionend', () => {
    kbComposing = false;
    const val = kbInput.value;
    if (val) {
      client.sendControl({ type: 'input', kind: 'text', text: val });
      kbInput.value = '';
    }
  });
  kbInput.addEventListener('beforeinput', (e) => {
    const ie = e as InputEvent;
    if (ie.inputType === 'deleteContentBackward' && !kbComposing && kbInput.value.length === 0) {
      if (performance.now() - lastKbSpecialKeyAt > 40) {
        lastKbSpecialKeyAt = performance.now();
        sendSpecialKey('Backspace');
      }
      e.preventDefault();
    } else if (ie.inputType === 'insertLineBreak' && !kbComposing) {
      if (performance.now() - lastKbSpecialKeyAt > 40) {
        lastKbSpecialKeyAt = performance.now();
        sendSpecialKey('Enter');
      }
      e.preventDefault();
    }
  });
  kbInput.addEventListener('input', () => {
    if (kbComposing) return;
    const val = kbInput.value;
    if (val) {
      client.sendControl({ type: 'input', kind: 'text', text: val });
      kbInput.value = '';
    }
  });

  const toggleAudio = () => {
    audioOn = !audioOn;
    const label = audioOn ? tr.audioOn : tr.audioOff;
    const html = `${icon(audioOn ? 'volume' : 'volume-x', 14)} <span>${escapeHtml(label)}</span>`;
    audioBtn.innerHTML = html;
    audioBtn.classList.toggle('primary', audioOn);
    hudAudioBtn.innerHTML = html;
    hudAudioBtn.classList.toggle('primary', audioOn);
    msAudioBtn.innerHTML = html;
    msAudioBtn.classList.toggle('primary', audioOn);
    client.setAudio(audioOn);
  };
  audioBtn.onclick = toggleAudio;
  hudAudioBtn.onclick = toggleAudio;
  msAudioBtn.onclick = toggleAudio;

  const setMobileSheet = (open: boolean) => {
    mobileSheetOpen = open;
    mobileSheetEl.style.display = open ? 'flex' : 'none';
    mpMenuBtn.setAttribute('aria-expanded', open ? 'true' : 'false');
    mpMenuBtn.classList.toggle('active', open);
    schedulePillDim();
  };
  mpMenuBtn.onclick = () => setMobileSheet(!mobileSheetOpen);
  mpKbBtn.onclick = () => {
    schedulePillDim();
    toggleSoftKeyboard();
  };
  mobilePillEl.addEventListener('pointerdown', () => schedulePillDim());
  (container.querySelector('#ms-close') as HTMLButtonElement).onclick = () => setMobileSheet(false);
  (container.querySelector('#ms-show-bar') as HTMLButtonElement).onclick = () => {
    mobileImmersiveForcedOff = true;
    applyMobileImmersive(false);
  };
  (container.querySelector('#ms-disp-map') as HTMLButtonElement).onclick = () => {
    setMobileSheet(false);
    toggleMap();
  };
  (container.querySelector('#ms-refresh-disp') as HTMLButtonElement).onclick = () => {
    refreshDispBtn.click();
  };
  (container.querySelector('#ms-ime') as HTMLButtonElement).onclick = () => {
    client.sendControl({ type: 'toggle_ime' });
  };
  (container.querySelector('#ms-reconnect') as HTMLButtonElement).onclick = () => {
    setMobileSheet(false);
    inputCtrl.resetZoom();
    showToast(tr.reconnecting, 'info');
    client.connect(transportSel.value as TransportMode, selectedDisplayId || undefined);
  };
  mobileSheetEl.querySelectorAll<HTMLButtonElement>('[data-ms-tab]').forEach((btn) => {
    btn.onclick = () => {
      const target = btn.dataset.msTab as RemoteSwitchableTab | undefined;
      setMobileSheet(false);
      if (target && target !== 'remote' && onSwitchTab) {
        onSwitchTab(target);
      }
    };
  });

  // Fullscreen & Auto-Hide Dynamic Island HUD Logic
  const clearHudTimer = () => {
    if (hudHideTimer !== null) {
      window.clearTimeout(hudHideTimer);
      hudHideTimer = null;
    }
  };

  const updateHudClasses = () => {
    const shouldShow = isFullscreen && (hudVisible || hudPinned || hudHovered || hudDropdownOpen);
    hudEl.classList.toggle('is-visible', shouldShow);
    hudEl.setAttribute('aria-hidden', shouldShow ? 'false' : 'true');
    hudGrabberEl.style.display = isFullscreen && !shouldShow ? 'flex' : 'none';
    hudPinBtn.title = hudPinned ? tr.unpinHud : tr.pinHud;
    hudPinBtn.classList.toggle('primary', hudPinned);
  };

  const scheduleHudHide = () => {
    clearHudTimer();
    if (!isFullscreen || hudPinned || hudHovered || hudDropdownOpen) return;
    hudHideTimer = window.setTimeout(() => {
      hudVisible = false;
      updateHudClasses();
    }, 2400);
  };

  const revealHud = () => {
    if (!isFullscreen) return;
    hudVisible = true;
    updateHudClasses();
    scheduleHudHide();
  };

  const setFullscreenState = (next: boolean) => {
    isFullscreen = next;
    shell.classList.toggle('is-fullscreen', next);
    fsBtn.innerHTML = `${icon(next ? 'minimize' : 'maximize', 14)} <span>${escapeHtml(next ? tr.exitFullscreen : tr.fullscreen)}</span>`;
    if (next) {
      hudVisible = true;
      updateHudClasses();
      scheduleHudHide();
    } else {
      clearHudTimer();
      hudVisible = false;
      hudHovered = false;
      hudDropdownOpen = false;
      updateHudClasses();
    }
  };

  const toggleFullscreen = () => {
    const docAny = document as unknown as {
      webkitFullscreenElement?: Element | null;
      webkitExitFullscreen?: () => Promise<void>;
    };
    const shellAny = shell as unknown as {
      webkitRequestFullscreen?: () => Promise<void>;
    };
    const nativeFsEl = document.fullscreenElement || docAny.webkitFullscreenElement;

    if (isFullscreen) {
      if (nativeFsEl) {
        const exitFn = document.exitFullscreen || docAny.webkitExitFullscreen;
        exitFn?.call(document).catch(() => {});
      }
      setFullscreenState(false);
    } else {
      const reqFn = shell.requestFullscreen || shellAny.webkitRequestFullscreen;
      if (reqFn) {
        reqFn
          .call(shell)
          .then(() => setFullscreenState(true))
          .catch(() => setFullscreenState(true));
      } else {
        setFullscreenState(true);
      }
    }
  };

  const onFullscreenChange = () => {
    const docAny = document as unknown as { webkitFullscreenElement?: Element | null };
    const active = Boolean(document.fullscreenElement || docAny.webkitFullscreenElement);
    if (!active && isFullscreen && !shell.classList.contains('is-fullscreen')) {
      setFullscreenState(false);
    } else if (active) {
      setFullscreenState(true);
    } else if (!active && isFullscreen) {
      setFullscreenState(false);
    }
  };
  document.addEventListener('fullscreenchange', onFullscreenChange);
  document.addEventListener('webkitfullscreenchange', onFullscreenChange);

  const onShellMouseMove = (e: MouseEvent) => {
    if (!isFullscreen) return;
    const rect = shell.getBoundingClientRect();
    if (e.clientY - rect.top <= 36) {
      revealHud();
    }
  };
  shell.addEventListener('mousemove', onShellMouseMove);

  hudEl.addEventListener('mouseenter', () => {
    hudHovered = true;
    clearHudTimer();
    updateHudClasses();
  });
  hudEl.addEventListener('mouseleave', () => {
    hudHovered = false;
    scheduleHudHide();
  });
  hudEl.addEventListener('focusin', () => {
    hudDropdownOpen = true;
    clearHudTimer();
    updateHudClasses();
  });
  hudEl.addEventListener('focusout', () => {
    window.setTimeout(() => {
      if (!hudEl.contains(document.activeElement)) {
        hudDropdownOpen = false;
        scheduleHudHide();
      }
    }, 120);
  });

  hudGrabberEl.onclick = () => revealHud();
  hudPinBtn.onclick = () => {
    hudPinned = !hudPinned;
    updateHudClasses();
    if (!hudPinned) scheduleHudHide();
  };
  (container.querySelector('#hud-exit-fs') as HTMLButtonElement).onclick = () => {
    if (isFullscreen) toggleFullscreen();
  };

  fsBtn.onclick = toggleFullscreen;
  fsMobileBtn.onclick = toggleFullscreen;

  (container.querySelector('#rm-reconnect') as HTMLButtonElement).onclick = () => {
    inputCtrl.resetZoom();
    showToast(tr.reconnecting, 'info');
    client.connect(transportSel.value as TransportMode, selectedDisplayId || undefined);
  };

  const openClipboardModal = () => {
    modalOpen = true;
    modalHost.innerHTML = `
      <div class="modal-backdrop" role="presentation">
        <div class="modal modal-sm" role="dialog" aria-modal="true" aria-labelledby="clip-title">
          <div class="row" style="justify-content:space-between;margin-bottom:12px">
            <strong id="clip-title" style="display:inline-flex;align-items:center;gap:6px">${icon('clipboard', 16)} ${escapeHtml(tr.clipboardTitle)}</strong>
            <button type="button" class="btn sm icon-btn" id="clip-close" aria-label="${escapeHtml(tr.close)}">${icon('x', 15)}</button>
          </div>
          <div class="field">
            <textarea id="clip-text" rows="5" placeholder="${escapeHtml(tr.clipboardPlaceholder)}"></textarea>
          </div>
          <div class="row" style="justify-content:flex-end">
            <button type="button" class="btn" id="clip-get">${icon('download', 14)} ${escapeHtml(tr.clipboardFetch)}</button>
            <button type="button" class="btn primary" id="clip-send">${icon('upload', 14)} ${escapeHtml(tr.clipboardSend)}</button>
          </div>
        </div>
      </div>
    `;
    const ta = modalHost.querySelector('#clip-text') as HTMLTextAreaElement;
    const onClipEsc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        closeClip();
      }
    };
    const closeClip = () => {
      window.removeEventListener('keydown', onClipEsc, true);
      modalOpen = false;
      modalHost.innerHTML = '';
    };
    window.addEventListener('keydown', onClipEsc, true);
    (modalHost.querySelector('.modal-backdrop') as HTMLElement).onclick = (e) => {
      if (e.target === e.currentTarget) closeClip();
    };
    (modalHost.querySelector('#clip-close') as HTMLButtonElement).onclick = closeClip;
    (modalHost.querySelector('#clip-get') as HTMLButtonElement).onclick = async () => {
      try {
        const res = await apiFetch<{ text: string }>('/api/remote/clipboard');
        ta.value = res.text;
        showToast(tr.clipboardSynced, 'success');
      } catch {
        // REST unavailable: the ordered readback fills the textarea via `clipboard_data`.
        client.sendControl({ type: 'clipboard_get' });
      }
    };
    (modalHost.querySelector('#clip-send') as HTMLButtonElement).onclick = async () => {
      const text = ta.value;
      try {
        await apiFetch('/api/remote/clipboard', {
          method: 'POST',
          body: JSON.stringify({ text }),
        });
      } catch {
        client.sendControl({ type: 'clipboard_set', text });
      }
      showToast(tr.clipboardSynced, 'success');
      closeClip();
    };
    requestAnimationFrame(() => ta.focus());
  };

  (container.querySelector('#rm-clip') as HTMLButtonElement).onclick = openClipboardModal;
  (container.querySelector('#hud-clip') as HTMLButtonElement).onclick = openClipboardModal;
  (container.querySelector('#ms-clip') as HTMLButtonElement).onclick = () => {
    setMobileSheet(false);
    openClipboardModal();
  };

  const isFullscreenHotkey = (e: KeyboardEvent): boolean =>
    e.code === 'F11' ||
    e.key === 'F11' ||
    (e.ctrlKey && e.altKey && (e.code === 'KeyF' || e.key.toLowerCase() === 'f'));

  const onKeyDown = (e: KeyboardEvent) => {
    if (modalOpen) return;
    if (isFullscreenHotkey(e)) {
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) {
        suppressedKeyUpCodes.add(e.code || e.key);
        inputCtrl.releaseModifiers({
          ctrl: e.ctrlKey,
          alt: e.altKey,
          shift: e.shiftKey,
          meta: e.metaKey,
        });
        toggleFullscreen();
      }
      return;
    }
    if (
      document.activeElement &&
      ['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement.tagName)
    ) {
      if (document.activeElement !== kbInput) return;
      if (kbComposing || e.isComposing || e.key === 'Unidentified' || e.key === 'Process') {
        return;
      }
      if (
        ['Backspace', 'Enter', 'Tab', 'Escape', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(
          e.key,
        )
      ) {
        if (e.key === 'Backspace' || e.key === 'Enter') {
          if (performance.now() - lastKbSpecialKeyAt <= 40) {
            e.preventDefault();
            return;
          }
          lastKbSpecialKeyAt = performance.now();
        }
        inputCtrl.handleKeyEvent(e, true);
      }
      return;
    }
    inputCtrl.handleKeyEvent(e, true);
  };

  const onKeyUp = (e: KeyboardEvent) => {
    const keyToken = e.code || e.key;
    if (suppressedKeyUpCodes.has(keyToken) || suppressedKeyUpCodes.has(e.code)) {
      suppressedKeyUpCodes.delete(keyToken);
      suppressedKeyUpCodes.delete(e.code);
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    if (modalOpen) return;
    if (
      document.activeElement &&
      ['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement.tagName)
    ) {
      if (document.activeElement !== kbInput) return;
      if (kbComposing || e.isComposing || e.key === 'Unidentified' || e.key === 'Process') {
        return;
      }
      if (
        ['Backspace', 'Enter', 'Tab', 'Escape', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(
          e.key,
        )
      ) {
        inputCtrl.handleKeyEvent(e, false);
      }
      return;
    }
    inputCtrl.handleKeyEvent(e, false);
  };

  window.addEventListener('keydown', onKeyDown, true);
  window.addEventListener('keyup', onKeyUp, true);

  client.connect(transportSel.value as TransportMode, selectedDisplayId || undefined);

  return {
    dispose: () => {
      clearHudTimer();
      if (pillDimTimer !== null) {
        window.clearTimeout(pillDimTimer);
        pillDimTimer = null;
      }
      document.body.classList.remove('mobile-immersive');
      window.removeEventListener('resize', onViewportResize);
      window.removeEventListener('orientationchange', onViewportResize);
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('keyup', onKeyUp, true);
      document.removeEventListener('fullscreenchange', onFullscreenChange);
      document.removeEventListener('webkitfullscreenchange', onFullscreenChange);
      shell.removeEventListener('mousemove', onShellMouseMove);
      if (document.fullscreenElement === shell) {
        document.exitFullscreen().catch(() => {});
      }
      inputCtrl.dispose();
      client.disconnect();
    },
  };
}

function loadShortcuts(): string[] {
  try {
    const raw = localStorage.getItem('link_shortcuts');
    if (raw) {
      const parsed = JSON.parse(raw);
      if (Array.isArray(parsed) && parsed.length > 0) return parsed;
    }
  } catch {
    // fallback
  }
  return [...DEFAULT_SHORTCUTS];
}
