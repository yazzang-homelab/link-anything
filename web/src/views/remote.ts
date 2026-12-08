import { apiFetch, HostInfo } from '../api';
import { Lang, t } from '../i18n';
import { InputController, InputMode } from '../input';
import { RemoteStreamClient, StreamStats, TransportKind } from '../rtc';

export interface RemoteViewHandle {
  dispose: () => void;
}

const DEFAULT_SHORTCUTS = ['Esc', 'Tab', 'Ctrl+C', 'Ctrl+V', 'Alt+Tab', 'Meta+D', 'Up', 'Down', 'Left', 'Right'];

export function mountRemoteView(
  container: HTMLElement,
  host: HostInfo,
  lang: Lang,
): RemoteViewHandle {
  const tr = t(lang);
  if (!host.permissions.allow_remote) {
    container.innerHTML = `<div class="card"><p>${tr.remoteDisabled}</p></div>`;
    return { dispose: () => {} };
  }

  let shortcuts: string[] = loadShortcuts();
  let audioOn = false;
  let clipboardModalOpen = false;

  container.innerHTML = `
    <div class="remote-shell">
      <div class="remote-toolbar">
        <span class="badge warn" id="rm-status">${tr.statusConnecting}</span>
        <span class="badge" id="rm-stats">-- fps</span>
        <select id="rm-display" aria-label="${tr.displayLabel}">
          ${host.displays
            .map(
              (d) =>
                `<option value="${escapeHtml(d.id)}" ${d.primary ? 'selected' : ''}>${escapeHtml(d.name)} (${d.width}x${d.height})</option>`,
            )
            .join('')}
        </select>
        <select id="rm-transport">
          <option value="auto">${tr.transportAuto}</option>
          <option value="webrtc">${tr.transportWebrtc}</option>
          <option value="ws-mjpeg">${tr.transportWs}</option>
        </select>
        <select id="rm-quality">
          <option value="auto">${tr.qualityAuto}</option>
          <option value="crisp">${tr.qualityCrisp}</option>
          <option value="balanced">${tr.qualityBalanced}</option>
          <option value="low">${tr.qualityLow}</option>
        </select>
        <select id="rm-mode">
          <option value="trackpad">${tr.modeTrackpad}</option>
          <option value="direct">${tr.modeDirect}</option>
          <option value="mouse">${tr.modeMouse}</option>
        </select>
        <button class="btn sm" id="rm-ime">${tr.imeToggle}</button>
        <button class="btn sm" id="rm-kb">${tr.keyboardBtn}</button>
        <button class="btn sm" id="rm-clip">${tr.clipboardBtn}</button>
        <button class="btn sm" id="rm-audio">${tr.audioOff}</button>
        <button class="btn sm" id="rm-fs">${tr.fullscreen}</button>
        <button class="btn sm primary" id="rm-reconnect">${tr.reconnect}</button>
      </div>
      <div class="remote-stage" id="rm-stage">
        <video id="rm-video" autoplay playsinline muted></video>
        <canvas id="rm-canvas" style="display:none"></canvas>
        <div class="virtual-cursor" id="rm-cursor"></div>
      </div>
      <div class="shortcut-bar" id="rm-shortcuts"></div>
      <div class="remote-hint">${tr.trackpadHint}</div>
      <input class="hidden-kb-input" id="rm-kb-input" type="text" autocomplete="off" autocapitalize="off" spellcheck="false">
      <div id="rm-clip-modal"></div>
    </div>
  `;

  const shell = container.querySelector('.remote-shell') as HTMLElement;
  const stage = container.querySelector('#rm-stage') as HTMLElement;
  const videoEl = container.querySelector('#rm-video') as HTMLVideoElement;
  const canvasEl = container.querySelector('#rm-canvas') as HTMLCanvasElement;
  const cursorEl = container.querySelector('#rm-cursor') as HTMLElement;
  const statusEl = container.querySelector('#rm-status') as HTMLElement;
  const statsEl = container.querySelector('#rm-stats') as HTMLElement;
  const displaySel = container.querySelector('#rm-display') as HTMLSelectElement;
  const transportSel = container.querySelector('#rm-transport') as HTMLSelectElement;
  const qualitySel = container.querySelector('#rm-quality') as HTMLSelectElement;
  const modeSel = container.querySelector('#rm-mode') as HTMLSelectElement;
  const kbInput = container.querySelector('#rm-kb-input') as HTMLInputElement;
  const clipModalHost = container.querySelector('#rm-clip-modal') as HTMLElement;

  const savedQuality = localStorage.getItem('link_default_quality') || 'auto';
  qualitySel.value = savedQuality;

  const isTouchDevice = 'ontouchstart' in window || navigator.maxTouchPoints > 0;
  modeSel.value = isTouchDevice ? 'trackpad' : 'mouse';

  let inputCtrl: InputController;

  const client = new RemoteStreamClient(videoEl, canvasEl, {
    onState: (st, detail) => {
      statusEl.className = 'badge ' + (st === 'connected' ? 'ok' : st === 'disconnected' ? 'err' : 'warn');
      const label =
        st === 'connected'
          ? tr.statusConnected
          : st === 'fallback'
            ? tr.statusFallback
            : st === 'connecting'
              ? tr.statusConnecting
              : tr.statusDisconnected;
      statusEl.textContent = detail ? `${label} (${detail})` : label;
    },
    onStats: (stats: StreamStats) => {
      const rtt = stats.rtt_ms !== undefined ? ` · ${stats.rtt_ms}ms` : '';
      statsEl.textContent = `${stats.width}x${stats.height} · ${Math.round(stats.fps)} fps · ${stats.bitrate_kbps} kbps${rtt}`;
    },
    onClipboard: (text: string) => {
      const ta = clipModalHost.querySelector('#clip-text') as HTMLTextAreaElement | null;
      if (ta) ta.value = text;
      navigator.clipboard?.writeText(text).catch(() => {});
    },
    onDisplays: (displays) => {
      displaySel.innerHTML = displays
        .map((d) => `<option value="${escapeHtml(d.id)}">${escapeHtml(d.name)} (${d.width}x${d.height})</option>`)
        .join('');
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
  inputCtrl.setDisplayId(displaySel.value || undefined);

  const renderShortcuts = () => {
    const bar = container.querySelector('#rm-shortcuts') as HTMLElement;
    bar.innerHTML =
      shortcuts
        .map((sc) => `<button class="btn sm" data-sc="${escapeHtml(sc)}">${escapeHtml(sc)}</button>`)
        .join('') + `<button class="btn sm" id="rm-add-sc">${tr.shortcutAdd}</button>`;

    bar.querySelectorAll<HTMLButtonElement>('[data-sc]').forEach((btn) => {
      btn.onclick = () => inputCtrl.sendShortcut(btn.dataset.sc || '');
    });
    const addBtn = bar.querySelector('#rm-add-sc') as HTMLButtonElement | null;
    if (addBtn) {
      addBtn.onclick = () => {
        const combo = prompt(tr.shortcutCustomPrompt);
        if (combo && combo.trim()) {
          shortcuts.push(combo.trim());
          localStorage.setItem('link_shortcuts', JSON.stringify(shortcuts));
          renderShortcuts();
        }
      };
    }
  };
  renderShortcuts();

  displaySel.onchange = () => {
    inputCtrl.setDisplayId(displaySel.value);
    client.sendControl({ type: 'select_display', id: displaySel.value });
  };

  transportSel.onchange = () => {
    client.connect(transportSel.value as TransportKind);
  };

  qualitySel.onchange = () => {
    const preset = qualitySel.value;
    const map: Record<string, { fps: number; max_edge: number; bitrate_kbps: number }> = {
      auto: { fps: 30, max_edge: 1600, bitrate_kbps: 3000 },
      crisp: { fps: 60, max_edge: 2560, bitrate_kbps: 7500 },
      balanced: { fps: 30, max_edge: 1280, bitrate_kbps: 2200 },
      low: { fps: 15, max_edge: 960, bitrate_kbps: 900 },
    };
    const cfg = map[preset] || map.auto;
    client.sendControl({ type: 'set_quality', preset, ...cfg });
  };

  modeSel.onchange = () => inputCtrl.setMode(modeSel.value as InputMode);

  (container.querySelector('#rm-ime') as HTMLButtonElement).onclick = () => {
    client.sendControl({ type: 'toggle_ime' });
  };

  (container.querySelector('#rm-kb') as HTMLButtonElement).onclick = () => {
    kbInput.focus();
  };

  kbInput.addEventListener('input', () => {
    const val = kbInput.value;
    if (val) {
      client.sendControl({ type: 'input', kind: 'text', text: val });
      kbInput.value = '';
    }
  });

  const onKeyDown = (e: KeyboardEvent) => {
    if (clipboardModalOpen) return;
    if (document.activeElement && ['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement.tagName)) {
      if (document.activeElement !== kbInput) return;
    }
    inputCtrl.handleKeyEvent(e, true);
  };

  const onKeyUp = (e: KeyboardEvent) => {
    if (clipboardModalOpen) return;
    if (document.activeElement && ['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement.tagName)) {
      if (document.activeElement !== kbInput) return;
    }
    inputCtrl.handleKeyEvent(e, false);
  };

  window.addEventListener('keydown', onKeyDown);
  window.addEventListener('keyup', onKeyUp);

  const audioBtn = container.querySelector('#rm-audio') as HTMLButtonElement;
  audioBtn.onclick = () => {
    audioOn = !audioOn;
    audioBtn.textContent = audioOn ? tr.audioOn : tr.audioOff;
    audioBtn.classList.toggle('primary', audioOn);
    client.setAudio(audioOn);
  };

  (container.querySelector('#rm-fs') as HTMLButtonElement).onclick = () => {
    if (document.fullscreenElement) {
      document.exitFullscreen().catch(() => {});
    } else {
      shell.requestFullscreen?.().catch(() => {});
    }
  };

  (container.querySelector('#rm-reconnect') as HTMLButtonElement).onclick = () => {
    inputCtrl.resetZoom();
    client.connect(transportSel.value as TransportKind);
  };

  (container.querySelector('#rm-clip') as HTMLButtonElement).onclick = () => {
    clipboardModalOpen = true;
    clipModalHost.innerHTML = `
      <div class="modal-backdrop">
        <div class="modal">
          <div class="row" style="justify-content:space-between;margin-bottom:10px">
            <strong>${tr.clipboardTitle}</strong>
            <button class="btn sm" id="clip-close">${tr.close}</button>
          </div>
          <div class="field">
            <textarea id="clip-text" rows="5" placeholder="${escapeHtml(tr.clipboardPlaceholder)}"></textarea>
          </div>
          <div class="row">
            <button class="btn" id="clip-get">${tr.clipboardFetch}</button>
            <button class="btn primary" id="clip-send">${tr.clipboardSend}</button>
          </div>
        </div>
      </div>
    `;
    const ta = clipModalHost.querySelector('#clip-text') as HTMLTextAreaElement;
    (clipModalHost.querySelector('#clip-close') as HTMLButtonElement).onclick = () => {
      clipboardModalOpen = false;
      clipModalHost.innerHTML = '';
    };
    (clipModalHost.querySelector('#clip-get') as HTMLButtonElement).onclick = async () => {
      client.sendControl({ type: 'clipboard_get' });
      try {
        const res = await apiFetch<{ text: string }>('/api/remote/clipboard');
        ta.value = res.text;
      } catch {
        // DataChannel will update asynchronously
      }
    };
    (clipModalHost.querySelector('#clip-send') as HTMLButtonElement).onclick = async () => {
      client.sendControl({ type: 'clipboard_set', text: ta.value });
      await apiFetch('/api/remote/clipboard', {
        method: 'POST',
        body: JSON.stringify({ text: ta.value }),
      }).catch(() => {});
      clipboardModalOpen = false;
      clipModalHost.innerHTML = '';
    };
  };

  client.connect(transportSel.value as TransportKind);

  return {
    dispose: () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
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

function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c] || c));
}
