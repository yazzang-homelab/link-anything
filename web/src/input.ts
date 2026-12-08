export type InputMode = 'trackpad' | 'direct' | 'mouse';

export interface KeyModifiers {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
}

export type InputEventMsg =
  | { kind: 'mouse_move_abs'; x: number; y: number; display_id?: string }
  | { kind: 'mouse_move_rel'; dx: number; dy: number }
  | { kind: 'mouse_button'; button: 'left' | 'right' | 'middle'; down: boolean }
  | { kind: 'mouse_scroll'; dx: number; dy: number }
  | { kind: 'key'; code: string; key: string; down: boolean; modifiers: KeyModifiers }
  | { kind: 'text'; text: string }
  | { kind: 'ime_toggle' };

export type SendControlFn = (msg: { type: string; [key: string]: unknown }) => void;

export class InputController {
  private mode: InputMode = 'trackpad';
  private sensitivity = 1.4;
  private displayId: string | undefined;
  private enabled = true;
  private cursorX = 0.5;
  private cursorY = 0.5;
  private zoom = 1;
  private panX = 0;
  private panY = 0;

  // Held key tracking so modifiers / keys never stick on fullscreen hotkeys or blur
  private heldKeys = new Map<string, { code: string; key: string; modifiers: KeyModifiers }>();

  // Touch state
  private activeTouches = new Map<number, { x: number; y: number }>();
  private touchStartTime = 0;
  private touchMoved = false;
  private twoFingerTap = false;
  private lastTouchPos: { x: number; y: number } | null = null;
  private lastPinchDist: number | null = null;
  private longPressTimer: number | null = null;
  private draggingLeft = false;
  private disposed = false;

  private readonly onWindowBlur = () => {
    this.releaseAllHeldKeys();
  };

  constructor(
    private stageEl: HTMLElement,
    private mediaEl: () => HTMLElement | null,
    private cursorEl: HTMLElement,
    private send: SendControlFn,
  ) {
    this.bindEvents();
    this.updateCursorUi();
    window.addEventListener('blur', this.onWindowBlur);
  }

  setMode(mode: InputMode): void {
    this.mode = mode;
    this.updateCursorUi();
  }

  setEnabled(enabled: boolean): void {
    if (this.enabled && !enabled) {
      this.releaseAllHeldKeys();
    }
    this.enabled = enabled;
    this.updateCursorUi();
  }

  setSensitivity(val: number): void {
    this.sensitivity = Math.max(0.4, Math.min(4.0, val));
  }

  setDisplayId(id: string | undefined): void {
    this.displayId = id;
  }

  resetZoom(): void {
    this.zoom = 1;
    this.panX = 0;
    this.panY = 0;
    this.applyTransform();
  }

  releaseModifiers(mods?: Partial<KeyModifiers>): void {
    const emptyMods: KeyModifiers = { ctrl: false, alt: false, shift: false, meta: false };
    const entries: Array<[boolean, string, string]> = [
      [Boolean(mods?.ctrl ?? true), 'ControlLeft', 'Control'],
      [Boolean(mods?.alt ?? true), 'AltLeft', 'Alt'],
      [Boolean(mods?.shift ?? false), 'ShiftLeft', 'Shift'],
      [Boolean(mods?.meta ?? false), 'MetaLeft', 'Meta'],
    ];
    for (const [shouldRelease, code, key] of entries) {
      if (shouldRelease || this.heldKeys.has(code)) {
        this.heldKeys.delete(code);
        if (this.enabled) {
          this.emitInput({ kind: 'key', code, key, down: false, modifiers: emptyMods });
        }
      }
    }
    // Also release right-side modifiers if held
    for (const code of ['ControlRight', 'AltRight', 'ShiftRight', 'MetaRight']) {
      const held = this.heldKeys.get(code);
      if (held) {
        this.heldKeys.delete(code);
        if (this.enabled) {
          this.emitInput({ kind: 'key', code, key: held.key, down: false, modifiers: emptyMods });
        }
      }
    }
  }

  releaseAllHeldKeys(): void {
    if (this.heldKeys.size === 0) return;
    const emptyMods: KeyModifiers = { ctrl: false, alt: false, shift: false, meta: false };
    for (const entry of this.heldKeys.values()) {
      this.emitInput({
        kind: 'key',
        code: entry.code,
        key: entry.key,
        down: false,
        modifiers: emptyMods,
      });
    }
    this.heldKeys.clear();
  }

  private updateCursorUi(): void {
    if (this.mode === 'trackpad' && this.enabled) {
      this.cursorEl.style.display = 'block';
      this.cursorEl.style.left = `${this.cursorX * 100}%`;
      this.cursorEl.style.top = `${this.cursorY * 100}%`;
    } else {
      this.cursorEl.style.display = 'none';
    }
  }

  private applyTransform(): void {
    const el = this.mediaEl();
    if (!el) return;
    el.style.transform = `translate(${this.panX}px, ${this.panY}px) scale(${this.zoom})`;
  }

  private emitInput(event: InputEventMsg): void {
    if (!this.enabled || this.disposed) return;
    this.send({ type: 'input', ...event });
  }

  private normalizedCoords(clientX: number, clientY: number): { x: number; y: number } | null {
    const target = this.mediaEl() || this.stageEl;
    const rect = target.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const x = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    const y = Math.max(0, Math.min(1, (clientY - rect.top) / rect.height));
    return { x, y };
  }

  private bindEvents(): void {
    this.stageEl.addEventListener('contextmenu', (e) => e.preventDefault());

    // Desktop Mouse Events
    this.stageEl.addEventListener('mousemove', (e) => {
      if (!this.enabled) return;
      if (this.mode === 'mouse' && document.pointerLockElement === this.stageEl) {
        this.emitInput({ kind: 'mouse_move_rel', dx: e.movementX, dy: e.movementY });
        return;
      }
      if (this.activeTouches.size > 0 || performance.now() - this.touchStartTime < 500) return;
      const pos = this.normalizedCoords(e.clientX, e.clientY);
      if (pos) {
        this.emitInput({
          kind: 'mouse_move_abs',
          x: pos.x,
          y: pos.y,
          display_id: this.displayId,
        });
      }
    });

    this.stageEl.addEventListener('mousedown', (e) => {
      if (!this.enabled) return;
      if (this.mode === 'mouse' && document.pointerLockElement !== this.stageEl) {
        this.stageEl.requestPointerLock?.();
      }
      const pos = this.normalizedCoords(e.clientX, e.clientY);
      if (pos && document.pointerLockElement !== this.stageEl) {
        this.emitInput({
          kind: 'mouse_move_abs',
          x: pos.x,
          y: pos.y,
          display_id: this.displayId,
        });
      }
      const button = e.button === 2 ? 'right' : e.button === 1 ? 'middle' : 'left';
      this.emitInput({ kind: 'mouse_button', button, down: true });
    });

    this.stageEl.addEventListener('mouseup', (e) => {
      if (!this.enabled) return;
      const button = e.button === 2 ? 'right' : e.button === 1 ? 'middle' : 'left';
      this.emitInput({ kind: 'mouse_button', button, down: false });
    });

    this.stageEl.addEventListener(
      'wheel',
      (e) => {
        e.preventDefault();
        if (!this.enabled) return;
        this.emitInput({ kind: 'mouse_scroll', dx: e.deltaX, dy: e.deltaY });
      },
      { passive: false },
    );

    // Touch Trackpad & Direct Touch Events
    this.stageEl.addEventListener(
      'touchstart',
      (e) => {
        e.preventDefault();
        for (const t of Array.from(e.changedTouches)) {
          this.activeTouches.set(t.identifier, { x: t.clientX, y: t.clientY });
        }
        const count = this.activeTouches.size;
        this.touchStartTime = performance.now();
        this.touchMoved = false;

        if (count === 1) {
          const t = e.touches[0];
          this.lastTouchPos = { x: t.clientX, y: t.clientY };
          this.twoFingerTap = false;

          if (this.mode === 'direct' && this.enabled) {
            const pos = this.normalizedCoords(t.clientX, t.clientY);
            if (pos) {
              this.emitInput({
                kind: 'mouse_move_abs',
                x: pos.x,
                y: pos.y,
                display_id: this.displayId,
              });
            }
          }

          this.clearLongPress();
          if (this.enabled) {
            this.longPressTimer = window.setTimeout(() => {
              if (!this.touchMoved && this.activeTouches.size === 1) {
                this.draggingLeft = true;
                this.emitInput({ kind: 'mouse_button', button: 'left', down: true });
              }
            }, 360);
          }
        } else if (count === 2) {
          this.clearLongPress();
          this.twoFingerTap = true;
          const [a, b] = Array.from(this.activeTouches.values());
          this.lastTouchPos = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
          this.lastPinchDist = Math.hypot(a.x - b.x, a.y - b.y);
        }
      },
      { passive: false },
    );

    this.stageEl.addEventListener(
      'touchmove',
      (e) => {
        e.preventDefault();
        for (const t of Array.from(e.changedTouches)) {
          this.activeTouches.set(t.identifier, { x: t.clientX, y: t.clientY });
        }
        const pts = Array.from(this.activeTouches.values());

        if (pts.length === 1 && this.lastTouchPos) {
          const dx = pts[0].x - this.lastTouchPos.x;
          const dy = pts[0].y - this.lastTouchPos.y;
          if (Math.hypot(dx, dy) > 3) {
            this.touchMoved = true;
            this.clearLongPress();
          }
          this.lastTouchPos = { ...pts[0] };

          if (!this.enabled) return;

          if (this.mode === 'direct') {
            const pos = this.normalizedCoords(pts[0].x, pts[0].y);
            if (pos) {
              this.emitInput({
                kind: 'mouse_move_abs',
                x: pos.x,
                y: pos.y,
                display_id: this.displayId,
              });
            }
          } else {
            const rect = (this.mediaEl() || this.stageEl).getBoundingClientRect();
            const w = Math.max(300, rect.width);
            const h = Math.max(200, rect.height);
            this.cursorX = Math.max(0, Math.min(1, this.cursorX + (dx * this.sensitivity) / w));
            this.cursorY = Math.max(0, Math.min(1, this.cursorY + (dy * this.sensitivity) / h));
            this.updateCursorUi();
            this.emitInput({
              kind: 'mouse_move_abs',
              x: this.cursorX,
              y: this.cursorY,
              display_id: this.displayId,
            });
          }
        } else if (pts.length === 2 && this.lastTouchPos) {
          const mid = { x: (pts[0].x + pts[1].x) / 2, y: (pts[0].y + pts[1].y) / 2 };
          const dist = Math.hypot(pts[0].x - pts[1].x, pts[0].y - pts[1].y);
          const dx = mid.x - this.lastTouchPos.x;
          const dy = mid.y - this.lastTouchPos.y;

          if (Math.hypot(dx, dy) > 5 || (this.lastPinchDist && Math.abs(dist - this.lastPinchDist) > 10)) {
            this.twoFingerTap = false;
            this.touchMoved = true;
          }

          if (this.lastPinchDist && Math.abs(dist - this.lastPinchDist) > 6) {
            const scaleFactor = dist / this.lastPinchDist;
            this.zoom = Math.max(1, Math.min(4, this.zoom * scaleFactor));
            if (this.zoom <= 1.02) {
              this.zoom = 1;
              this.panX = 0;
              this.panY = 0;
            }
            this.applyTransform();
          } else if (this.zoom > 1.05) {
            this.panX += dx;
            this.panY += dy;
            this.applyTransform();
          } else if (this.enabled) {
            this.emitInput({ kind: 'mouse_scroll', dx: -dx * 1.8, dy: -dy * 1.8 });
          }

          this.lastTouchPos = mid;
          this.lastPinchDist = dist;
        }
      },
      { passive: false },
    );

    const onTouchEndOrCancel = (e: TouchEvent) => {
      for (const t of Array.from(e.changedTouches)) {
        this.activeTouches.delete(t.identifier);
      }
      this.clearLongPress();

      if (this.draggingLeft && this.activeTouches.size === 0) {
        this.draggingLeft = false;
        this.emitInput({ kind: 'mouse_button', button: 'left', down: false });
        return;
      }

      if (e.type === 'touchcancel') return;

      const elapsed = performance.now() - this.touchStartTime;
      if (this.twoFingerTap && this.activeTouches.size === 0 && elapsed < 350) {
        this.twoFingerTap = false;
        this.emitInput({ kind: 'mouse_button', button: 'right', down: true });
        this.emitInput({ kind: 'mouse_button', button: 'right', down: false });
        return;
      }

      if (!this.touchMoved && this.activeTouches.size === 0 && elapsed < 260) {
        this.emitInput({ kind: 'mouse_button', button: 'left', down: true });
        this.emitInput({ kind: 'mouse_button', button: 'left', down: false });
      }
    };

    this.stageEl.addEventListener('touchend', onTouchEndOrCancel);
    this.stageEl.addEventListener('touchcancel', onTouchEndOrCancel);
  }

  private clearLongPress(): void {
    if (this.longPressTimer !== null) {
      window.clearTimeout(this.longPressTimer);
      this.longPressTimer = null;
    }
  }

  handleKeyEvent(e: KeyboardEvent, down: boolean): void {
    if (this.disposed || !this.enabled) return;
    if (
      e.key === 'HangulMode' ||
      e.code === 'HangulMode' ||
      (e.code === 'AltRight' && !e.ctrlKey && !e.metaKey)
    ) {
      if (down) {
        e.preventDefault();
        this.emitInput({ kind: 'ime_toggle' });
      }
      return;
    }
    e.preventDefault();
    const modifiers: KeyModifiers = {
      ctrl: e.ctrlKey,
      alt: e.altKey,
      shift: e.shiftKey,
      meta: e.metaKey,
    };
    if (down) {
      this.heldKeys.set(e.code, { code: e.code, key: e.key, modifiers });
    } else {
      this.heldKeys.delete(e.code);
    }
    this.emitInput({
      kind: 'key',
      code: e.code,
      key: e.key,
      down,
      modifiers,
    });
  }

  sendShortcut(combo: string): void {
    if (!this.enabled) return;
    const parts = combo.split('+').map((p) => p.trim());
    const mods: KeyModifiers = {
      ctrl: parts.some((p) => p.toLowerCase() === 'ctrl'),
      alt: parts.some((p) => p.toLowerCase() === 'alt'),
      shift: parts.some((p) => p.toLowerCase() === 'shift'),
      meta: parts.some((p) => ['meta', 'win', 'cmd'].includes(p.toLowerCase())),
    };
    const mainKey = parts.find(
      (p) => !['ctrl', 'alt', 'shift', 'meta', 'win', 'cmd'].includes(p.toLowerCase()),
    );

    const modKeys: Array<[boolean, string, string]> = [
      [mods.ctrl, 'ControlLeft', 'Control'],
      [mods.alt, 'AltLeft', 'Alt'],
      [mods.shift, 'ShiftLeft', 'Shift'],
      [mods.meta, 'MetaLeft', 'Meta'],
    ];

    for (const [active, code, key] of modKeys) {
      if (active) this.emitInput({ kind: 'key', code, key, down: true, modifiers: mods });
    }
    if (mainKey) {
      const code = normalizeKeyToCode(mainKey);
      this.emitInput({ kind: 'key', code, key: mainKey, down: true, modifiers: mods });
      this.emitInput({ kind: 'key', code, key: mainKey, down: false, modifiers: mods });
    }
    for (const [active, code, key] of [...modKeys].reverse()) {
      if (active) this.emitInput({ kind: 'key', code, key, down: false, modifiers: mods });
    }
  }

  dispose(): void {
    this.disposed = true;
    this.clearLongPress();
    window.removeEventListener('blur', this.onWindowBlur);
    this.releaseAllHeldKeys();
  }
}

function normalizeKeyToCode(k: string): string {
  const lower = k.toLowerCase();
  if (lower === 'esc' || lower === 'escape') return 'Escape';
  if (lower === 'tab') return 'Tab';
  if (lower === 'enter' || lower === 'return') return 'Enter';
  if (lower === 'space') return 'Space';
  if (lower === 'del' || lower === 'delete') return 'Delete';
  if (lower === 'backspace') return 'Backspace';
  if (lower === 'up' || lower === 'arrowup') return 'ArrowUp';
  if (lower === 'down' || lower === 'arrowdown') return 'ArrowDown';
  if (lower === 'left' || lower === 'arrowleft') return 'ArrowLeft';
  if (lower === 'right' || lower === 'arrowright') return 'ArrowRight';
  if (lower.startsWith('f') && /^f\d{1,2}$/.test(lower)) return k.toUpperCase();
  if (k.length === 1 && /[a-z]/i.test(k)) return `Key${k.toUpperCase()}`;
  if (k.length === 1 && /[0-9]/.test(k)) return `Digit${k}`;
  return k;
}
