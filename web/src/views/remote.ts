import { DisplayInfo, escapeHtml, fetchRemoteDisplays, HostInfo, TransportMode } from '../api';
import { onBack } from '../back';
import { copyText } from '../clipboard';
import { LinkPhase, LinkSupervisor } from '../connection';
import { describeError } from '../errors';
import { fill, Lang, t, Translations } from '../i18n';
import { icon, IconName } from '../icons';
import { InputController, InputMode, parseShortcut } from '../input';
import { SoftKeyboard } from '../keyboard';
import type { Tab } from '../main';
import { openTextDialog } from '../modal';
import {
  CaptureState,
  isWebCodecsH264Supported,
  QualitySettings,
  RemoteStreamClient,
  SessionStateInfo,
  StreamStats,
} from '../rtc';
import { showToast } from '../toast';
import { ScaleMode, Viewport } from '../viewport';
import { openClipboardDialog } from './clipboard';
import { guideWasSeen, openGuide } from './guide';
import { FullscreenHud } from './hud';
import { StageOverlay } from './overlay';
import { diagnosticsHtml, monitorMapHtml, StatsHistory } from './panels';

export interface RemoteViewHooks {
  onSwitchTab: (tab: Tab) => void;
  onLink: (live: boolean) => void;
  onLoginRejected: (revoked: boolean) => void;
  /** Asks the PC again what is allowed. */
  onRefresh: () => void;
}

const QUALITY_PRESETS: Record<string, Omit<QualitySettings, 'preset'>> = {
  auto: { fps: 60, max_edge: 1920, bitrate_kbps: 6000 },
  crisp: { fps: 60, max_edge: 3840, bitrate_kbps: 14000 },
  balanced: { fps: 30, max_edge: 1600, bitrate_kbps: 3500 },
  low: { fps: 20, max_edge: 1024, bitrate_kbps: 1000 },
};
const SCALE_MODES: ScaleMode[] = ['fit', 'fill', 'stretch'];
const INPUT_MODES: InputMode[] = ['trackpad', 'direct', 'mouse'];

const PILL_DIM_MS = 2500;
/** Do not repeat why nothing happens for every tap. */
const BLOCKED_PAUSE_MS = 4000;

function savedChoice<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  const saved = localStorage.getItem(key) as T | null;
  return saved !== null && allowed.includes(saved) ? saved : fallback;
}

/** What the user chose for the screen. Kept while the app is open, also when other tabs were used. */
const choices: { displayId: string; transport: TransportMode; audio: boolean } = {
  displayId: '',
  transport: 'auto',
  audio: false,
};

function preferredDisplay(displays: DisplayInfo[], currentId: string): string {
  if (displays.some((d) => d.id === currentId)) return currentId;
  return (displays.find((d) => d.primary) ?? displays[0])?.id ?? '';
}

// --- Shortcuts -----------------------------------------------------------------------------------

const SHORTCUTS_KEY = 'link_shortcuts';
const ARROWS: Record<string, string> = { Up: '↑', Down: '↓', Left: '←', Right: '→' };

function defaultShortcuts(mac: boolean): string[] {
  return mac
    ? ['Esc', 'Tab', 'Cmd+C', 'Cmd+V', 'Cmd+Tab', 'Cmd+Space', 'Cmd+Q', 'Up', 'Down', 'Left', 'Right']
    : ['Esc', 'Tab', 'Ctrl+C', 'Ctrl+V', 'Alt+Tab', 'Alt+F4', 'Win+D', 'Up', 'Down', 'Left', 'Right'];
}

/** The shortcuts that the user added. Earlier versions saved the default ones with them. */
function loadShortcuts(defaults: string[]): string[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(SHORTCUTS_KEY) ?? '[]');
    if (!Array.isArray(saved)) return [];
    return saved.filter((s): s is string => typeof s === 'string' && !defaults.includes(s) && s !== 'Meta+D');
  } catch {
    return [];
  }
}

// --- Template ------------------------------------------------------------------------------------

type Options = Array<[value: string, label: string]>;

function optionsHtml(options: Options, prefix = ''): string {
  return options
    .map(([value, label]) => `<option value="${escapeHtml(value)}">${escapeHtml(prefix + label)}</option>`)
    .join('');
}

function displayOptions(displays: DisplayInfo[]): Options {
  return displays.map((d, i) => [d.id, `${i + 1}. ${d.name} (${d.width}×${d.height})${d.primary ? ' ★' : ''}`]);
}

function template(tr: Translations, host: HostInfo): string {
  const e = escapeHtml;
  const quality: Options = [
    ['auto', tr.qualityAuto],
    ['crisp', tr.qualityCrisp],
    ['balanced', tr.qualityBalanced],
    ['low', tr.qualityLow],
  ];
  const transport: Options = [
    ['auto', tr.transportAuto],
    ['web-rtc', tr.transportWebrtc],
    ['ws-h264', tr.transportWsH264],
    ['ws-tile', tr.transportWsTile],
    ['ws-mjpeg', tr.transportWsMjpeg],
  ];
  const mode: Options = [
    ['trackpad', tr.modeTrackpad],
    ['direct', tr.modeDirect],
    ['mouse', tr.modeMouse],
  ];
  const scale: Options = [
    ['fit', tr.scaleFit],
    ['fill', tr.scaleFill],
    ['stretch', tr.scaleStretch],
  ];
  /** A select for the bars, where the label has to be part of the options. */
  const barSelect = (id: string, label: string, options: Options, cls = '') =>
    `<select id="${id}" class="${cls}" aria-label="${e(label)}" title="${e(label)}">${optionsHtml(options, `${label}: `)}</select>`;
  /** A select with its label above it. */
  const field = (id: string, label: string, options: Options, cls = '') =>
    `<label class="ms-field ${cls}"><span>${e(label)}</span><select id="${id}">${optionsHtml(options)}</select></label>`;
  const button = (id: string, name: IconName, label: string, cls = '') =>
    `<button type="button" class="btn ${cls}" id="${id}">${icon(name, 15)} <span>${e(label)}</span></button>`;
  const iconButton = (id: string, name: IconName, label: string, cls = '') =>
    `<button type="button" class="btn icon-btn ${cls}" id="${id}" title="${e(label)}" aria-label="${e(label)}">${icon(name, 15)}</button>`;
  const tab = (id: Tab, name: IconName, label: string) =>
    `<button type="button" class="ms-tab" data-ms-tab="${id}">${icon(name, 18)}<span>${e(label)}</span></button>`;

  return `
    <div class="remote-shell" id="rm-shell">
      <div class="remote-toolbar" id="rm-toolbar">
        <div class="remote-toolbar-head">
          <span class="badge warn" id="rm-status" role="status"></span>
          <button type="button" class="badge badge-btn" id="rm-stats" aria-expanded="false" title="${e(tr.diagnosticsTitle)}"></button>
          <span class="badge" id="rm-lock-badge" hidden></span>
          <button type="button" class="btn sm" id="rm-ctrl-btn" hidden></button>
          <div class="remote-head-spacer"></div>
          <button type="button" class="btn sm mobile-only" id="rm-drawer-toggle" aria-expanded="false" aria-controls="rm-controls-group" aria-label="${e(tr.controlsBtn)}">${icon('sliders', 14)} <span>${e(tr.controlsBtn)}</span></button>
          ${iconButton('rm-fs-mobile', 'maximize', tr.hideTopBar, 'sm mobile-only')}
        </div>
        <div class="remote-controls-group" id="rm-controls-group">
          <div class="remote-display-wrap">
            <div class="monitor-chips" data-chips></div>
            ${iconButton('rm-disp-map-btn', 'multi-monitor', tr.monitorMap, 'sm needs-displays')}
            <select id="rm-display" aria-label="${e(tr.displayLabel)}"></select>
            ${iconButton('rm-refresh-disp', 'refresh', tr.refreshDisplays, 'sm')}
          </div>
          ${barSelect('rm-quality', tr.quality, quality)}
          ${barSelect('rm-scale', tr.scaleLabel, scale)}
          ${barSelect('rm-mode', tr.inputMode, mode, 'needs-control')}
          ${barSelect('rm-transport', tr.connectionType, transport)}
          ${button('rm-ime', 'globe', tr.imeToggle, 'sm needs-control')}
          ${button('rm-kb', 'keyboard', tr.keyboardBtn, 'sm needs-control')}
          ${button('rm-clip', 'clipboard', tr.clipboardBtn, 'sm needs-control needs-clipboard')}
          ${button('rm-audio', 'volume-x', tr.audioOff, 'sm needs-audio')}
          ${button('rm-guide', 'help', tr.guideBtn, 'sm needs-control needs-touch')}
          ${button('rm-fs', 'maximize', tr.fullscreen, 'sm desktop-only')}
          ${button('rm-reconnect', 'refresh', tr.reconnect, 'sm')}
        </div>
      </div>

      <button type="button" class="hud-grabber" id="rm-hud-grabber" aria-label="${e(tr.showHud)}">
        <span class="hud-grabber-bar"></span>
      </button>
      <div class="remote-hud" id="rm-hud">
        <span class="badge warn" id="hud-status"></span>
        <button type="button" class="badge badge-btn" id="hud-stats" title="${e(tr.diagnosticsTitle)}"></button>
        <div class="monitor-chips" data-chips></div>
        ${iconButton('hud-disp-map-btn', 'multi-monitor', tr.monitorMap, 'sm needs-displays')}
        <select id="hud-display" class="needs-displays" aria-label="${e(tr.displayLabel)}"></select>
        ${barSelect('hud-quality', tr.quality, quality)}
        ${barSelect('hud-transport', tr.connectionType, transport)}
        <span class="badge" id="hud-lock-badge" hidden></span>
        <button type="button" class="btn sm" id="hud-ctrl-btn" hidden></button>
        ${iconButton('hud-clip', 'clipboard', tr.clipboardBtn, 'sm needs-control needs-clipboard')}
        ${button('hud-audio', 'volume-x', tr.audioOff, 'sm needs-audio')}
        ${iconButton('hud-pin', 'pin', tr.pinHud, 'sm')}
        ${button('hud-exit-fs', 'minimize', tr.exitFullscreen, 'sm primary')}
      </div>

      <div class="mobile-pill" id="rm-mobile-pill" hidden>
        <span class="mp-info" id="mp-info">
          <span class="mp-dot warn" id="mp-dot"></span>
          <span class="mp-fps" id="mp-fps"></span>
        </span>
        <div class="monitor-chips mp-chips" id="mp-disp-chips" data-chips></div>
        <button type="button" class="mp-btn mp-scale-btn" id="mp-scale"></button>
        <button type="button" class="mp-btn needs-control" id="mp-kb" aria-label="${e(tr.keyboardBtn)}" aria-pressed="false">${icon('keyboard', 18)}</button>
        <button type="button" class="mp-btn" id="mp-lock" hidden></button>
        <button type="button" class="mp-btn" id="mp-menu" aria-label="${e(tr.controlsBtn)}" aria-expanded="false" aria-controls="rm-mobile-sheet">${icon('sliders', 18)}</button>
      </div>

      <div class="ms-scrim" id="ms-scrim" hidden></div>
      <div class="mobile-sheet" id="rm-mobile-sheet" role="dialog" aria-label="${e(tr.controlsBtn)}" hidden>
        <div class="ms-head">
          <div class="ms-title">
            <strong>${icon('monitor', 15)} <span>${e(host.name)}</span></strong>
            <small id="ms-state"></small>
          </div>
          <button type="button" class="btn icon-btn" id="ms-close" aria-label="${e(tr.close)}">${icon('x', 17)}</button>
        </div>
        <nav class="ms-tabs" id="ms-tabs" aria-label="${e(tr.mainMenu)}">
          ${tab('files', 'folder', tr.tabFiles)}
          ${tab('video', 'video', tr.tabVideo)}
          ${tab('devices', 'users', tr.tabDevices)}
          ${tab('settings', 'settings', tr.tabSettings)}
        </nav>
        <button type="button" class="btn" id="ms-ctrl-btn" hidden></button>
        <div class="ms-actions">
          ${button('ms-ime', 'globe', tr.imeToggle, 'needs-control')}
          ${button('ms-clip', 'clipboard', tr.clipboardBtn, 'needs-control needs-clipboard')}
          ${button('ms-audio', 'volume-x', tr.audioOff, 'needs-audio')}
          ${button('ms-guide', 'help', tr.guideBtn, 'needs-control')}
          ${button('ms-show-bar', 'minimize', tr.showTopBar)}
          ${button('ms-reconnect', 'refresh', tr.reconnect)}
        </div>
        <div class="ms-fields">
          <div class="ms-field ms-field-wide">
            <span id="ms-display-label">${e(tr.displayLabel)}</span>
            <div class="ms-row">
              <select id="ms-display" aria-labelledby="ms-display-label"></select>
              ${iconButton('ms-disp-map', 'multi-monitor', tr.monitorMap, 'needs-displays')}
              ${iconButton('ms-refresh-disp', 'refresh', tr.refreshDisplays)}
            </div>
          </div>
          ${field('ms-mode', tr.inputMode, mode, 'needs-control')}
          ${field('ms-scale', tr.scaleLabel, scale)}
          ${field('ms-quality', tr.quality, quality)}
          ${field('ms-transport', tr.connectionType, transport)}
        </div>
        <div class="ms-shortcuts needs-control" id="ms-shortcuts" role="group" aria-label="${e(tr.shortcutsLabel)}"></div>
      </div>

      <div class="remote-stage-wrap">
        <div class="stage-overlay" id="rm-overlay"></div>
        <div class="remote-stage" id="rm-stage">
          <div class="remote-picture" id="rm-picture">
            <video id="rm-video" autoplay playsinline muted></video>
            <canvas id="rm-canvas" style="display:none"></canvas>
          </div>
          <div class="virtual-cursor" id="rm-cursor"></div>
        </div>
        <div class="kb-preview" id="rm-kb-preview" aria-hidden="true" hidden></div>
        <div class="remote-panel" id="rm-panel" role="dialog" hidden></div>
      </div>

      <div class="shortcut-bar needs-control" id="rm-shortcuts" role="group" aria-label="${e(tr.shortcutsLabel)}"></div>
      <div class="remote-hint" id="rm-hint"></div>
      <div class="key-row" id="rm-keyrow" hidden></div>
      <input class="hidden-kb-input" id="rm-kb-input" type="text" aria-label="${e(tr.typeHere)}" autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false" enterkeyhint="enter" tabindex="-1">
      <div id="rm-modal-host"></div>
    </div>
  `;
}

// --- View ----------------------------------------------------------------------------------------

export function mountRemoteView(
  container: HTMLElement,
  host: HostInfo,
  lang: Lang,
  hooks: RemoteViewHooks,
): () => void {
  const tr = t(lang);
  if (!host.permissions.allow_remote) {
    container.innerHTML = `
      <div class="empty-state">
        ${icon('monitor', 30)}
        <strong>${escapeHtml(tr.remoteOffTitle)}</strong>
        <p>${escapeHtml(tr.remoteOffText)}</p>
        <button type="button" class="btn primary">${icon('refresh', 15)} ${escapeHtml(tr.retry)}</button>
      </div>
    `;
    container.querySelector('button')!.onclick = hooks.onRefresh;
    return () => {};
  }

  container.innerHTML = template(tr, host);
  const $ = <T extends HTMLElement = HTMLElement>(id: string) =>
    container.querySelector<T>(`#${id}`)!;
  const each = (ids: string[], use: (el: HTMLElement) => void) => ids.forEach((id) => use($(id)));

  const shell = $('rm-shell');
  const stage = $('rm-stage');
  const modalHost = $('rm-modal-host');
  const pill = $('rm-mobile-pill');
  const sheet = $('rm-mobile-sheet');
  const panelEl = $('rm-panel');

  const mac = host.capabilities.os === 'macos';
  const isTouch = 'ontouchstart' in window || navigator.maxTouchPoints > 0;
  shell.classList.toggle('no-touch', !isTouch);
  shell.classList.toggle('no-clipboard', !host.permissions.allow_clipboard);
  shell.classList.toggle('no-audio', !host.permissions.allow_audio);

  let displays: DisplayInfo[] = host.displays;
  let displayId = preferredDisplay(displays, choices.displayId);
  let stats: StreamStats | null = null;
  const history = new StatsHistory();
  let session: SessionStateInfo | null = null;
  let phase: LinkPhase = { kind: 'connecting' };
  let capture: CaptureState = 'live';
  let captureDetail = '';
  let hasFrame = false;
  let audioOn = choices.audio && host.permissions.allow_audio;
  let panel: 'diagnostics' | 'map' | null = null;

  // --- Picture and input ------------------------------------------------------------------------

  const view = new Viewport(stage, $('rm-picture'), () => input.updateCursorUi());

  const client = new RemoteStreamClient($<HTMLVideoElement>('rm-video'), $<HTMLCanvasElement>('rm-canvas'), {
    onState: (state) => link.onStreamState(state),
    onSessionEnded: (reason) => link.onSessionEnded(reason),
    onCaptureState: (state, detail) => {
      capture = state;
      captureDetail = detail;
      showOverlay();
    },
    onFirstFrame: () => {
      hasFrame = true;
      showOverlay();
      if (isTouch && !guideWasSeen() && rights().canControl && !isModalOpen()) showGuide();
    },
    onMediaSize: (width, height) => view.setMediaSize(width, height),
    onInputReset: () => input.forgetHeld(),
    onStats: (next) => {
      stats = next;
      history.add(next);
      showStats();
      if (panel === 'diagnostics') renderPanel();
    },
    onClipboard: (text) => void takeClipboard(text),
    onDisplays: (list) => useDisplays(list),
    onDisplaySelected: ({ id }) => showDisplay(id),
    onSessionState: (state) => {
      const before = session;
      session = state;
      if (state.active_display) showDisplay(state.active_display);
      // The link dropped while this device had the control, and the PC still counts the old session.
      const oldId = before?.session_id;
      if (oldId && oldId !== state.session_id && before.lock_holder === oldId && state.lock_holder === oldId) {
        client.sendControl({ type: 'request_input_control' });
      }
      if (before && before.role !== state.role) {
        showToast(state.role === 'view_only' ? tr.roleViewOnly : tr.roleController, 'info');
      }
      showRights();
    },
  });

  const input: InputController = new InputController(stage, view, $('rm-cursor'), client.sendControl, {
    blocked: () => explainBlocked(),
    acted: () => keyboard.releaseOnce(),
    released: () => keyboard.showModifiers(),
  });
  input.setSensitivity(Number(localStorage.getItem('link_trackpad_speed') || '1.4'));
  input.setHost({
    os: host.capabilities.os,
    clipboard: host.permissions.allow_clipboard,
  });

  const keyboard: SoftKeyboard = new SoftKeyboard(
    $<HTMLInputElement>('rm-kb-input'),
    $('rm-keyrow'),
    $('rm-kb-preview'),
    input,
    {
      onToggle: (open) => {
        // The picture keeps its size; only the visible part gets smaller.
        view.setFrameHeight(open ? view.stageHeight : 0);
        shell.classList.toggle('is-typing', open);
        each(['rm-kb', 'mp-kb'], (el) => el.setAttribute('aria-pressed', String(open)));
        if (!open) shell.removeAttribute('style');
        dimPill();
      },
      onVisibleArea: (height, offsetTop) => {
        shell.style.setProperty('--visible-h', `${height}px`);
        shell.style.setProperty('--visible-top', `${offsetTop}px`);
      },
    },
    { lang, tr, mac },
  );

  const stageObserver = new ResizeObserver(() => {
    view.measure();
    if (keyboard.isOpen) input.followCursor();
  });

  // --- Connection -------------------------------------------------------------------------------

  const link = new LinkSupervisor(client, choices.transport, {
    onPhase: (next) => showPhase(next),
    onLoginRejected: hooks.onLoginRejected,
    onTransportFallback: () => {
      choices.transport = 'auto';
      transports.set('auto');
      showToast(tr.transportFallback, 'warn');
    },
  });
  const overlay = new StageOverlay($('rm-overlay'), host.name, tr, () => link.reconnect());
  const showOverlay = () => overlay.update({ phase, capture, captureDetail, hasFrame });

  const showPhase = (next: LinkPhase) => {
    phase = next;
    const live = isLive();
    if (!live) {
      hasFrame = false;
      capture = 'live';
      stats = null;
      showStats();
    }
    input.setLinkUp(live);
    hooks.onLink(live);
    const [cls, text] = {
      connecting: ['warn', tr.statusConnecting],
      live: ['ok', tr.statusConnected],
      unstable: ['warn', tr.statusUnstable],
      waiting: ['err', tr.statusReconnecting],
      retrying: ['err', tr.statusReconnecting],
      ended: ['err', tr.statusDisconnected],
    }[next.kind];
    each(['rm-status', 'hud-status'], (el) => {
      el.className = `badge ${cls}`;
      el.textContent = text;
    });
    $('mp-dot').className = `mp-dot ${cls}`;
    $('mp-info').title = text;
    showRights();
    showOverlay();
  };

  const showStats = () => {
    const delay = stats?.input_rtt_ms ?? stats?.rtt_ms;
    // Nothing is sent while nothing changes. "0 fps" would look like a fault.
    const fps = stats && stats.fps > 0 ? `${Math.ceil(stats.fps)} fps` : '– fps';
    const text = delay != null ? `${fps} · ${delay} ms` : fps;
    each(['rm-stats', 'hud-stats'], (el) => (el.textContent = text));
    $('mp-fps').textContent = stats ? fps : '';
  };

  // --- Who controls the PC ----------------------------------------------------------------------

  const rights = () => {
    const viewOnly = session ? session.role === 'view_only' : host.view_only === true;
    const exclusive = session?.policy === 'single_lock';
    const locked = exclusive && session?.lock_holder !== session?.session_id;
    const noInput = host.capabilities.input_backend === 'disabled';
    return {
      viewOnly,
      exclusive,
      locked,
      /** Nobody has the control, so it can simply be taken. */
      free: locked && !viewOnly && !session?.lock_holder,
      noInput,
      canControl: !viewOnly && !locked && !noInput,
    };
  };

  const rightsLabel = (): { text: string; cls: string; icon: IconName } => {
    const r = rights();
    if (r.viewOnly || r.noInput) return { text: tr.roleViewOnly, cls: 'warn', icon: 'eye' };
    if (r.exclusive) {
      if (!r.locked) return { text: tr.inputLockYou, cls: 'ok', icon: 'unlock' };
      return { text: r.free ? tr.inputLockFree : tr.inputLockOther, cls: 'warn', icon: 'lock' };
    }
    if (session?.policy === 'host_priority') {
      return { text: tr.inputHostPriority, cls: '', icon: 'shield' };
    }
    return { text: tr.roleController, cls: 'ok', icon: 'unlock' };
  };

  const isLive = () => phase.kind === 'live' || phase.kind === 'unstable';

  const showRights = () => {
    const r = rights();
    input.setEnabled(r.canControl);
    if (!r.canControl) keyboard.close();
    shell.classList.toggle('is-watching', !r.canControl);
    const label = rightsLabel();
    each(['rm-lock-badge', 'hud-lock-badge'], (el) => {
      el.className = `badge ${label.cls}`;
      el.innerHTML = `${icon(label.icon, 12)} ${escapeHtml(label.text)}`;
      el.hidden = !isLive();
    });
    each(['rm-ctrl-btn', 'hud-ctrl-btn', 'ms-ctrl-btn'], (el) => {
      el.hidden = !r.exclusive || r.viewOnly || !isLive();
      el.textContent = r.locked ? tr.requestControl : tr.releaseControl;
      el.classList.toggle('primary', r.locked);
    });
    const lockBtn = $('mp-lock');
    lockBtn.hidden = r.canControl;
    lockBtn.innerHTML = icon(label.icon, 18);
    lockBtn.setAttribute('aria-label', r.locked && !r.viewOnly ? tr.requestControl : label.text);
    showState();
    showHint();
  };

  const toggleLock = () => {
    client.sendControl({
      type: rights().locked ? 'request_input_control' : 'release_input_control',
    });
  };

  let blockedAt = -Infinity;
  const explainBlocked = () => {
    const r = rights();
    if (r.free) {
      toggleLock();
      return;
    }
    if (performance.now() - blockedAt < BLOCKED_PAUSE_MS) return;
    blockedAt = performance.now();
    if (r.locked && !r.viewOnly) {
      showToast(tr.blockedLock, 'warn', { label: tr.requestControl, run: toggleLock });
    } else {
      showToast(r.viewOnly ? tr.blockedViewOnly : tr.blockedNoInput, 'warn');
    }
  };

  /** The lock in the pill: takes the control if that is possible, or says why not. */
  const takeOrExplain = () => {
    const r = rights();
    if (r.locked && !r.viewOnly) {
      toggleLock();
    } else {
      blockedAt = -Infinity;
      explainBlocked();
    }
  };

  /** One line in the phone menu: connection and rights. */
  const showState = () => {
    $('ms-state').textContent = [$('rm-status').textContent, isLive() && session && rightsLabel().text]
      .filter(Boolean)
      .join(' · ');
  };

  // --- Choices ----------------------------------------------------------------------------------

  /** The same choice in the toolbar, the full screen bar and the phone menu. */
  const linkSelects = (ids: string[], onPick: (value: string) => void) => {
    const selects = ids.map((id) => $<HTMLSelectElement>(id));
    const set = (value: string) => selects.forEach((sel) => (sel.value = value));
    for (const sel of selects) {
      sel.onchange = () => {
        set(sel.value);
        // The keys belong to the PC again.
        sel.blur();
        onPick(sel.value);
      };
    }
    return { set, selects };
  };

  const displaySelects = linkSelects(['rm-display', 'hud-display', 'ms-display'], (id) => pickDisplay(id));

  const showDisplay = (id: string) => {
    displayId = id;
    input.setDisplayId(id || undefined);
    displaySelects.set(id);
    container.querySelectorAll<HTMLElement>('[data-chip]').forEach((chip) => {
      const active = chip.dataset.chip === id;
      chip.classList.toggle('active', active);
      chip.setAttribute('aria-pressed', String(active));
    });
    if (panel === 'map') renderPanel();
  };

  const pickDisplay = (id: string) => {
    choices.displayId = id;
    showDisplay(id);
    client.selectDisplay(id);
    showToast(`${tr.displaySwitched}: ${displays.find((d) => d.id === id)?.name ?? id}`, 'info');
  };

  const useDisplays = (list: DisplayInfo[]) => {
    displays = list;
    shell.classList.toggle('one-display', list.length < 2);
    const html = optionsHtml(displayOptions(list));
    displaySelects.selects.forEach((sel) => (sel.innerHTML = html));
    container.querySelectorAll<HTMLElement>('[data-chips]').forEach((wrap) => {
      wrap.innerHTML = list
        .map(
          (d, i) =>
            `<button type="button" class="monitor-chip" data-chip="${escapeHtml(d.id)}" title="${escapeHtml(d.name)}" aria-label="${escapeHtml(`${tr.displayLabel} ${i + 1}: ${d.name}`)}">${i + 1}</button>`,
        )
        .join('');
    });
    const next = preferredDisplay(list, displayId);
    const lost = next !== '' && next !== displayId;
    showDisplay(next);
    if (lost) client.selectDisplay(next);
  };
  shell.addEventListener('click', (e) => {
    const chip = (e.target as HTMLElement).closest<HTMLElement>('[data-chip]');
    if (chip?.dataset.chip) pickDisplay(chip.dataset.chip);
  });

  const refreshDisplays = async (e: Event) => {
    const button = e.currentTarget as HTMLButtonElement;
    button.disabled = true;
    try {
      const list = await fetchRemoteDisplays();
      if (list.length > 0) useDisplays(list);
    } catch (err) {
      showToast(describeError(tr, err), 'error');
    }
    button.disabled = false;
  };

  const qualities = linkSelects(['rm-quality', 'hud-quality', 'ms-quality'], (preset) => {
    localStorage.setItem('link_default_quality', preset);
    client.setQuality({ preset, ...QUALITY_PRESETS[preset] });
  });
  const transports = linkSelects(['rm-transport', 'hud-transport', 'ms-transport'], (mode) => {
    choices.transport = mode as TransportMode;
    link.setTransport(choices.transport);
  });
  transports.set(choices.transport);
  const modes = linkSelects(['rm-mode', 'ms-mode'], (mode) => useMode(mode as InputMode));
  const scales = linkSelects(['rm-scale', 'ms-scale'], (scale) => useScale(scale as ScaleMode));

  const useMode = (mode: InputMode) => {
    modes.set(mode);
    localStorage.setItem('link_input_mode', mode);
    input.setMode(mode);
    showHint();
  };
  const currentMode = () => modes.selects[0].value as InputMode;

  const showHint = () => {
    const mouse = currentMode() === 'mouse';
    $('rm-hint').textContent =
      isTouch || !rights().canControl ? '' : mouse ? tr.mouseLockHint : tr.mouseHint;
  };

  const useScale = (scale: ScaleMode) => {
    scales.set(scale);
    localStorage.setItem('link_view_scale', scale);
    stage.classList.toggle('scale-stretch', scale === 'stretch');
    view.setMode(scale);
    const label = { fit: tr.scaleFit, fill: tr.scaleFill, stretch: tr.scaleStretch }[scale];
    const button = $('mp-scale');
    button.textContent = label;
    button.setAttribute('aria-label', `${tr.scaleLabel}: ${label}`);
  };

  const showAudio = () => {
    each(['rm-audio', 'hud-audio', 'ms-audio'], (el) => {
      el.innerHTML = `${icon(audioOn ? 'volume' : 'volume-x', 15)} <span>${escapeHtml(audioOn ? tr.audioOn : tr.audioOff)}</span>`;
      el.classList.toggle('primary', audioOn);
      el.setAttribute('aria-pressed', String(audioOn));
    });
  };
  const toggleAudio = () => {
    audioOn = !audioOn;
    choices.audio = audioOn;
    client.setAudio(audioOn);
    showAudio();
  };

  void isWebCodecsH264Supported().then((supported) => {
    if (supported) return;
    transports.selects.forEach((sel) => {
      const option = sel.querySelector<HTMLOptionElement>('option[value="ws-h264"]')!;
      option.disabled = true;
      option.textContent = tr.transportNeedsHttps;
    });
  });

  // --- Clipboard, shortcuts, guide --------------------------------------------------------------

  const isModalOpen = () => document.querySelector('.modal-backdrop') !== null;
  const beforeModal = () => {
    setSheet(false);
    keyboard.close();
    input.releaseHeld();
  };

  let lastClipboard = '';
  /** Text was copied on the PC: puts it on the clipboard of this device too. */
  const takeClipboard = async (text: string) => {
    // Nothing, when a picture was copied or sharing is off: keep what this device has.
    if (!text || text === lastClipboard) return;
    lastClipboard = text;
    // The old way to copy needs the focus and would close the soft keyboard.
    if ((navigator.clipboard || !keyboard.isOpen) && (await copyText(text))) {
      if (isTouch) showToast(tr.clipboardSynced, 'success');
      return;
    }
    showToast(tr.clipboardArrived, 'info', {
      label: tr.copy,
      run: async () => {
        const copied = await copyText(text);
        showToast(copied ? tr.copied : tr.copyFailed, copied ? 'success' : 'error');
      },
    });
  };

  const showClipboard = () => {
    beforeModal();
    openClipboardDialog(modalHost, tr);
  };
  const showGuide = () => {
    beforeModal();
    openGuide(modalHost, tr, currentMode());
  };

  const defaults = defaultShortcuts(mac);
  let customShortcuts = loadShortcuts(defaults);
  const saveShortcuts = () => {
    localStorage.setItem(SHORTCUTS_KEY, JSON.stringify(customShortcuts));
    renderShortcuts();
  };
  const renderShortcuts = () => {
    const html = `
      ${defaults.map((sc) => `<button type="button" class="btn sm" data-sc="${escapeHtml(sc)}" aria-label="${escapeHtml(sc)}">${escapeHtml(ARROWS[sc] ?? sc)}</button>`).join('')}
      ${customShortcuts
        .map(
          (sc, i) => `
            <span class="sc-custom">
              <button type="button" class="btn sm" data-sc="${escapeHtml(sc)}">${escapeHtml(sc)}</button>
              <button type="button" class="btn sm icon-btn" data-sc-remove="${i}" aria-label="${escapeHtml(fill(tr.shortcutRemove, { name: sc }))}">${icon('x', 12)}</button>
            </span>`,
        )
        .join('')}
      <button type="button" class="btn sm" data-sc-add>${icon('plus', 13)} ${escapeHtml(tr.shortcutAdd)}</button>
    `;
    each(['rm-shortcuts', 'ms-shortcuts'], (el) => (el.innerHTML = html));
  };
  const addShortcut = async () => {
    beforeModal();
    const combo = await openTextDialog(modalHost, {
      title: tr.shortcutModalTitle,
      label: tr.shortcutCustomPrompt,
      placeholder: tr.shortcutPlaceholder,
      confirmLabel: tr.confirm,
      cancelLabel: tr.cancel,
      submit: (value) => (parseShortcut(value).code ? null : tr.shortcutInvalid),
    });
    if (!combo) return;
    customShortcuts = [...customShortcuts, combo];
    saveShortcuts();
  };
  each(['rm-shortcuts', 'ms-shortcuts'], (el) => {
    el.onclick = (e) => {
      const button = (e.target as HTMLElement).closest('button');
      if (!button) return;
      const { sc, scRemove } = button.dataset;
      if (sc) {
        input.sendShortcut(sc);
      } else if (scRemove) {
        customShortcuts = customShortcuts.filter((_, i) => i !== Number(scRemove));
        saveShortcuts();
      } else {
        void addShortcut();
      }
    };
  });

  // --- Panels -----------------------------------------------------------------------------------

  const renderPanel = () => {
    panelEl.hidden = panel === null;
    $('rm-stats').setAttribute('aria-expanded', String(panel === 'diagnostics'));
    if (panel === null) return;
    panelEl.setAttribute('aria-label', panel === 'map' ? tr.monitorMap : tr.diagnosticsTitle);
    panelEl.innerHTML =
      panel === 'map'
        ? monitorMapHtml(tr, displays, displayId)
        : diagnosticsHtml(tr, stats, history, {
            transport: client.getActiveTransportLabel(),
            encoder: session?.encoder_backend ?? '',
            capture: session?.capture_backend || host.capabilities.capture_backend,
          });
  };
  const togglePanel = (which: 'diagnostics' | 'map') => {
    panel = panel === which ? null : which;
    renderPanel();
  };
  panelEl.onclick = (e) => {
    const target = e.target as HTMLElement;
    const id = target.closest<HTMLElement>('[data-display]')?.dataset.display;
    if (!id && !target.closest('[data-close]')) return;
    panel = null;
    renderPanel();
    if (id) pickDisplay(id);
  };

  // --- Phones: picture on the whole screen, controls in a small pill ------------------------------

  /** The choice of the user; null = depends on the size of the screen. */
  let immersive: boolean | null = null;
  let sheetOpen = false;
  let dimTimer: number | null = null;

  const dimPill = () => {
    if (dimTimer !== null) window.clearTimeout(dimTimer);
    dimTimer = null;
    pill.classList.remove('is-dimmed');
    if (pill.hidden || sheetOpen) return;
    dimTimer = window.setTimeout(() => pill.classList.add('is-dimmed'), PILL_DIM_MS);
  };

  const setSheet = (open: boolean) => {
    sheetOpen = open;
    sheet.hidden = !open;
    $('ms-scrim').hidden = !open;
    $('mp-menu').setAttribute('aria-expanded', String(open));
    if (open) {
      keyboard.close();
      $('ms-close').focus({ preventScroll: true });
    }
    dimPill();
  };

  const layOut = () => {
    // A keyboard makes the window smaller, but that is not another device.
    if (keyboard.isOpen) return;
    const compact = isTouch && (immersive ?? (innerWidth <= 960 || innerHeight <= 540));
    document.body.classList.toggle('mobile-immersive', compact);
    shell.classList.toggle('is-mobile-immersive', compact);
    pill.hidden = !compact || hud.isActive;
    if (!compact) setSheet(false);
    dimPill();
  };

  const setImmersive = (on: boolean) => {
    immersive = on;
    layOut();
  };

  const hud: FullscreenHud = new FullscreenHud(
    { shell, bar: $('rm-hud'), grabber: $('rm-hud-grabber'), pin: $('hud-pin'), toggle: $('rm-fs') },
    tr,
    () => layOut(),
  );

  let windowWidth = innerWidth;
  const onResize = () => {
    if (innerWidth !== windowWidth && keyboard.isOpen) view.setFrameHeight(0);
    windowWidth = innerWidth;
    layOut();
  };
  window.addEventListener('resize', onResize);

  // --- Buttons ----------------------------------------------------------------------------------

  const onClick = (ids: string[], run: (e: MouseEvent) => void) =>
    each(ids, (el) => (el.onclick = run));
  onClick(['rm-ctrl-btn', 'hud-ctrl-btn', 'ms-ctrl-btn'], toggleLock);
  onClick(['mp-lock'], takeOrExplain);
  onClick(['rm-stats', 'hud-stats'], () => togglePanel('diagnostics'));
  onClick(['rm-disp-map-btn', 'hud-disp-map-btn'], () => togglePanel('map'));
  onClick(['ms-disp-map'], () => {
    setSheet(false);
    togglePanel('map');
  });
  onClick(['rm-refresh-disp', 'ms-refresh-disp'], (e) => void refreshDisplays(e));
  onClick(['rm-ime', 'ms-ime'], () => input.toggleIme());
  onClick(['rm-clip', 'hud-clip', 'ms-clip'], showClipboard);
  onClick(['rm-audio', 'hud-audio', 'ms-audio'], toggleAudio);
  onClick(['rm-guide', 'ms-guide'], showGuide);
  onClick(['rm-kb', 'mp-kb'], () => {
    dimPill();
    keyboard.toggle();
  });
  // Keeps the focus where it is, so that a second tap closes the keyboard.
  each(['rm-kb', 'mp-kb'], (el) => el.addEventListener('mousedown', (e) => e.preventDefault()));
  onClick(['rm-reconnect', 'ms-reconnect'], () => {
    setSheet(false);
    view.reset();
    link.reconnect();
  });
  onClick(['mp-menu'], () => setSheet(!sheetOpen));
  onClick(['ms-close', 'ms-scrim'], () => setSheet(false));
  onClick(['ms-show-bar'], () => setImmersive(false));
  onClick(['rm-fs-mobile'], () => setImmersive(true));
  onClick(['hud-exit-fs'], () => hud.toggle());
  onClick(['mp-scale'], () => {
    const scale = scales.selects[0].value as ScaleMode;
    useScale(SCALE_MODES[(SCALE_MODES.indexOf(scale) + 1) % SCALE_MODES.length]);
    dimPill();
  });
  onClick(['rm-drawer-toggle'], (e) => {
    const open = shell.classList.toggle('is-drawer-open');
    const button = e.currentTarget as HTMLElement;
    button.setAttribute('aria-expanded', String(open));
    button.classList.toggle('primary', open);
  });
  pill.addEventListener('pointerdown', dimPill);
  const forgetBack = onBack(() => {
    if (keyboard.isOpen) keyboard.close();
    else if (sheetOpen) setSheet(false);
    else if (panel) togglePanel(panel);
    else return false;
    return true;
  });
  $('ms-tabs').onclick = (e) => {
    const target = (e.target as HTMLElement).closest<HTMLElement>('[data-ms-tab]');
    if (target) hooks.onSwitchTab(target.dataset.msTab as Tab);
  };

  // --- Keys of a real keyboard -------------------------------------------------------------------

  const suppressedKeyUps = new Set<string>();
  const isFullscreenHotkey = (e: KeyboardEvent) =>
    e.isTrusted && (e.code === 'F11' || (e.ctrlKey && e.altKey && e.code === 'KeyF'));
  /** Keys go to the PC unless they belong to a dialog or a field of this page. */
  const belongsToPc = (e: KeyboardEvent) =>
    !isModalOpen() &&
    (!e.isTrusted || !['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement?.tagName ?? ''));

  const onKeyDown = (e: KeyboardEvent) => {
    if (isFullscreenHotkey(e) && !isModalOpen()) {
      e.preventDefault();
      e.stopPropagation();
      if (e.repeat) return;
      suppressedKeyUps.add(e.code);
      input.releaseModifiers({ ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey, meta: e.metaKey });
      hud.toggle();
    } else if (belongsToPc(e)) {
      input.handleKeyEvent(e, true);
    }
  };
  const onKeyUp = (e: KeyboardEvent) => {
    if (suppressedKeyUps.delete(e.code)) {
      e.preventDefault();
      e.stopPropagation();
    } else if (belongsToPc(e)) {
      input.handleKeyEvent(e, false);
    }
  };
  window.addEventListener('keydown', onKeyDown, true);
  window.addEventListener('keyup', onKeyUp, true);

  // --- Start ------------------------------------------------------------------------------------

  const quality = savedChoice('link_default_quality', Object.keys(QUALITY_PRESETS), 'auto');
  qualities.set(quality);
  // The host starts with its automatic quality.
  if (quality !== 'auto') client.setQuality({ preset: quality, ...QUALITY_PRESETS[quality] });
  if (audioOn) client.setAudio(true);
  client.setInitialDisplay(displayId || undefined);
  useDisplays(displays);
  useMode(savedChoice('link_input_mode', INPUT_MODES, isTouch ? 'trackpad' : 'mouse'));
  useScale(savedChoice('link_view_scale', SCALE_MODES, 'fit'));
  showAudio();
  showRights();
  renderShortcuts();
  layOut();
  stageObserver.observe(stage);
  link.reconnect();

  return () => {
    if (dimTimer !== null) window.clearTimeout(dimTimer);
    window.removeEventListener('resize', onResize);
    window.removeEventListener('keydown', onKeyDown, true);
    window.removeEventListener('keyup', onKeyUp, true);
    forgetBack();
    document.body.classList.remove('mobile-immersive');
    stageObserver.disconnect();
    overlay.dispose();
    link.dispose();
    hud.dispose();
    keyboard.dispose();
    input.dispose();
    client.dispose();
  };
}
