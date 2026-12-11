export type InputMode = 'trackpad' | 'direct' | 'mouse';
export type ScaleMode = 'fit' | 'fill' | 'stretch';

export interface KeyModifiers {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
}

export type InputEventMsg =
  | { kind: 'mouse_move_abs'; x: number; y: number; display_id?: string }
  | { kind: 'mouse_move_rel'; dx: number; dy: number }
  | {
      kind: 'mouse_button';
      button: 'left' | 'right' | 'middle';
      down: boolean;
      x?: number;
      y?: number;
      display_id?: string;
    }
  | { kind: 'mouse_scroll'; dx: number; dy: number }
  | { kind: 'key'; code: string; key: string; down: boolean; modifiers: KeyModifiers }
  | { kind: 'text'; text: string }
  | { kind: 'ime_toggle' };

export type SendControlFn = (msg: { type: string; [key: string]: unknown }) => void;

interface HeldKey {
  code: string;
  key: string;
  modifiers: KeyModifiers;
}

/** Safety net for browsers that do not fire `paste` outside editable elements. */
const PASTE_EVENT_WAIT_MS = 100;

/** 한/영: `HangulMode` key, the dedicated key (`Lang1`), or right Alt on Korean layouts. */
export function isImeToggleKey(e: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'metaKey'>): boolean {
  return (
    e.key === 'HangulMode' ||
    e.code === 'HangulMode' ||
    e.code === 'Lang1' ||
    (e.code === 'AltRight' && !e.ctrlKey && !e.metaKey)
  );
}

export type ClipboardShortcut = 'copy' | 'cut' | 'paste';

/** Ctrl/Cmd + C/X/V (Shift allowed for terminal-style chords); Alt combos are not clipboard ops. */
export function clipboardShortcut(
  e: Pick<KeyboardEvent, 'code' | 'ctrlKey' | 'metaKey' | 'altKey'>,
): ClipboardShortcut | null {
  if (!(e.ctrlKey || e.metaKey) || e.altKey) return null;
  if (e.code === 'KeyC') return 'copy';
  if (e.code === 'KeyX') return 'cut';
  if (e.code === 'KeyV') return 'paste';
  return null;
}

export class InputController {
  private mode: InputMode = 'trackpad';
  private scaleMode: ScaleMode = 'fit';
  private sensitivity = 1.4;
  private displayId: string | undefined;
  private enabled = true;
  private cursorX = 0.5;
  private cursorY = 0.5;
  private zoom = 1;
  private panX = 0;
  private panY = 0;

  // Held key tracking so modifiers / keys never stick on fullscreen hotkeys or blur
  private heldKeys = new Map<string, HeldKey>();
  // Paste chord held back until the browser's `paste` event hands over the local clipboard
  private pendingPaste: { key: HeldKey; queued: InputEventMsg[]; timer: number } | null = null;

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

  // Leading-edge + 8ms trailing coalescing for high-frequency pointer/scroll events
  private lastMoveSentMs = 0;
  private pendingAbsMove: { x: number; y: number; display_id?: string } | null = null;
  private pendingRelMove: { dx: number; dy: number } | null = null;
  private pendingScroll: { dx: number; dy: number } | null = null;
  private coalesceTimer: number | null = null;

  private readonly onWindowBlur = () => {
    this.finishOrderedPaste(null);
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
    window.addEventListener('paste', this.onPasteEvent, true);
  }

  setMode(mode: InputMode): void {
    this.mode = mode;
    this.updateCursorUi();
  }

  setScaleMode(mode: ScaleMode): void {
    this.scaleMode = mode;
    this.updateCursorUi();
  }

  setEnabled(enabled: boolean): void {
    if (this.enabled && !enabled) {
      this.finishOrderedPaste(null);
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

  private renderedMediaRect(): { left: number; top: number; width: number; height: number } | null {
    const target = this.mediaEl() || this.stageEl;
    const rect = target.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;

    let intrinsicW = 0;
    let intrinsicH = 0;
    if (target instanceof HTMLVideoElement) {
      intrinsicW = target.videoWidth;
      intrinsicH = target.videoHeight;
    } else if (target instanceof HTMLCanvasElement) {
      intrinsicW = target.width;
      intrinsicH = target.height;
    }

    if (intrinsicW <= 0 || intrinsicH <= 0 || this.scaleMode === 'stretch') {
      return { left: rect.left, top: rect.top, width: rect.width, height: rect.height };
    }

    const mediaAspect = intrinsicW / intrinsicH;
    const boxAspect = rect.width / rect.height;

    if (this.scaleMode === 'fit') {
      if (boxAspect > mediaAspect) {
        const paintedW = rect.height * mediaAspect;
        return {
          left: rect.left + (rect.width - paintedW) / 2,
          top: rect.top,
          width: paintedW,
          height: rect.height,
        };
      }
      const paintedH = rect.width / mediaAspect;
      return {
        left: rect.left,
        top: rect.top + (rect.height - paintedH) / 2,
        width: rect.width,
        height: paintedH,
      };
    }

    // 'fill' (object-fit: cover)
    if (boxAspect > mediaAspect) {
      const paintedH = rect.width / mediaAspect;
      return {
        left: rect.left,
        top: rect.top + (rect.height - paintedH) / 2,
        width: rect.width,
        height: paintedH,
      };
    }
    const paintedW = rect.height * mediaAspect;
    return {
      left: rect.left + (rect.width - paintedW) / 2,
      top: rect.top,
      width: paintedW,
      height: rect.height,
    };
  }

  private updateCursorUi(): void {
    if (this.mode === 'trackpad' && this.enabled) {
      this.cursorEl.style.display = 'block';
      const stageRect = this.stageEl.getBoundingClientRect();
      const mediaRect = this.renderedMediaRect();
      if (mediaRect && stageRect.width > 0 && stageRect.height > 0) {
        const px = mediaRect.left - stageRect.left + this.cursorX * mediaRect.width;
        const py = mediaRect.top - stageRect.top + this.cursorY * mediaRect.height;
        this.cursorEl.style.left = '0px';
        this.cursorEl.style.top = '0px';
        this.cursorEl.style.transform = `translate3d(${px}px, ${py}px, 0)`;
      } else {
        this.cursorEl.style.transform = '';
        this.cursorEl.style.left = `${this.cursorX * 100}%`;
        this.cursorEl.style.top = `${this.cursorY * 100}%`;
      }
    } else {
      this.cursorEl.style.display = 'none';
    }
  }

  private applyTransform(): void {
    const el = this.mediaEl();
    if (!el) return;
    el.style.transform = `translate(${this.panX}px, ${this.panY}px) scale(${this.zoom})`;
    this.updateCursorUi();
  }

  private clearCoalesceTimer(): void {
    if (this.coalesceTimer !== null) {
      window.clearTimeout(this.coalesceTimer);
      this.coalesceTimer = null;
    }
  }

  private flushCoalescedMoves(sendAbs: boolean): void {
    this.clearCoalesceTimer();
    const abs = this.pendingAbsMove;
    const rel = this.pendingRelMove;
    const scr = this.pendingScroll;
    this.pendingAbsMove = null;
    this.pendingRelMove = null;
    this.pendingScroll = null;
    if (abs && sendAbs) {
      this.send({ type: 'input', kind: 'mouse_move_abs', ...abs });
    }
    if (rel && (rel.dx !== 0 || rel.dy !== 0)) {
      this.send({ type: 'input', kind: 'mouse_move_rel', dx: rel.dx, dy: rel.dy });
    }
    if (scr && (scr.dx !== 0 || scr.dy !== 0)) {
      this.send({ type: 'input', kind: 'mouse_scroll', dx: scr.dx, dy: scr.dy });
    }
    this.lastMoveSentMs = performance.now();
  }

  private scheduleCoalesceFlush(): void {
    if (this.coalesceTimer !== null) return;
    const elapsed = performance.now() - this.lastMoveSentMs;
    const delay = Math.max(1, 8 - elapsed);
    this.coalesceTimer = window.setTimeout(() => {
      this.coalesceTimer = null;
      if (!this.enabled || this.disposed) return;
      this.flushCoalescedMoves(true);
    }, delay);
  }

  private emitInput(event: InputEventMsg): void {
    if (!this.enabled || this.disposed) return;
    const now = performance.now();

    if (event.kind === 'mouse_move_abs') {
      if (now - this.lastMoveSentMs >= 8 && this.coalesceTimer === null) {
        this.lastMoveSentMs = now;
        this.pendingAbsMove = null;
        this.send({ type: 'input', ...event });
      } else {
        this.pendingAbsMove = { x: event.x, y: event.y, display_id: event.display_id };
        this.scheduleCoalesceFlush();
      }
      return;
    }

    if (event.kind === 'mouse_move_rel') {
      if (now - this.lastMoveSentMs >= 8 && this.coalesceTimer === null) {
        this.lastMoveSentMs = now;
        this.send({ type: 'input', ...event });
      } else {
        if (this.pendingRelMove) {
          this.pendingRelMove.dx += event.dx;
          this.pendingRelMove.dy += event.dy;
        } else {
          this.pendingRelMove = { dx: event.dx, dy: event.dy };
        }
        this.scheduleCoalesceFlush();
      }
      return;
    }

    if (event.kind === 'mouse_scroll') {
      if (now - this.lastMoveSentMs >= 8 && this.coalesceTimer === null) {
        this.lastMoveSentMs = now;
        this.send({ type: 'input', ...event });
      } else {
        if (this.pendingScroll) {
          this.pendingScroll.dx += event.dx;
          this.pendingScroll.dy += event.dy;
        } else {
          this.pendingScroll = { dx: event.dx, dy: event.dy };
        }
        this.scheduleCoalesceFlush();
      }
      return;
    }

    if (event.kind === 'mouse_button') {
      // Atomic motion barrier: fold pending abs move directly into the click packet when present.
      const hasExplicitPos = typeof event.x === 'number' && typeof event.y === 'number';
      const pending = this.pendingAbsMove;
      this.flushCoalescedMoves(false);
      if (!hasExplicitPos && pending) {
        this.send({
          type: 'input',
          ...event,
          x: pending.x,
          y: pending.y,
          display_id: pending.display_id ?? this.displayId,
        });
      } else {
        this.send({ type: 'input', ...event });
      }
      return;
    }

    // Discrete key/text/ime events flush any pending pointer state first.
    this.flushCoalescedMoves(true);
    this.send({ type: 'input', ...event });
  }

  private normalizedCoords(clientX: number, clientY: number): { x: number; y: number } | null {
    const rect = this.renderedMediaRect();
    if (!rect || rect.width <= 0 || rect.height <= 0) return null;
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
      const button = e.button === 2 ? 'right' : e.button === 1 ? 'middle' : 'left';
      const pos =
        document.pointerLockElement !== this.stageEl
          ? this.normalizedCoords(e.clientX, e.clientY)
          : null;
      this.emitInput({
        kind: 'mouse_button',
        button,
        down: true,
        ...(pos ? { x: pos.x, y: pos.y, display_id: this.displayId } : {}),
      });
    });

    this.stageEl.addEventListener('mouseup', (e) => {
      if (!this.enabled) return;
      const button = e.button === 2 ? 'right' : e.button === 1 ? 'middle' : 'left';
      const pos =
        document.pointerLockElement !== this.stageEl
          ? this.normalizedCoords(e.clientX, e.clientY)
          : null;
      this.emitInput({
        kind: 'mouse_button',
        button,
        down: false,
        ...(pos ? { x: pos.x, y: pos.y, display_id: this.displayId } : {}),
      });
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
        this.emitInput({
          kind: 'mouse_button',
          button: 'left',
          down: false,
          ...(this.mode === 'trackpad'
            ? { x: this.cursorX, y: this.cursorY, display_id: this.displayId }
            : {}),
        });
        return;
      }

      if (e.type === 'touchcancel') return;

      const elapsed = performance.now() - this.touchStartTime;
      if (this.twoFingerTap && this.activeTouches.size === 0 && elapsed < 350) {
        this.twoFingerTap = false;
        const pos =
          this.mode === 'trackpad'
            ? { x: this.cursorX, y: this.cursorY, display_id: this.displayId }
            : {};
        this.emitInput({ kind: 'mouse_button', button: 'right', down: true, ...pos });
        this.emitInput({ kind: 'mouse_button', button: 'right', down: false, ...pos });
        return;
      }

      if (!this.touchMoved && this.activeTouches.size === 0 && elapsed < 260) {
        const pos =
          this.mode === 'trackpad'
            ? { x: this.cursorX, y: this.cursorY, display_id: this.displayId }
            : {};
        this.emitInput({ kind: 'mouse_button', button: 'left', down: true, ...pos });
        this.emitInput({ kind: 'mouse_button', button: 'left', down: false, ...pos });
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
    // Checked before the composition guard: with a local Korean IME active the browser may report
    // the 한/영 key itself as `Process`/composing, which used to swallow the toggle entirely.
    if (isImeToggleKey(e)) {
      e.preventDefault();
      if (down && !e.repeat) {
        this.emitInput({ kind: 'ime_toggle' });
      }
      return;
    }
    if (e.isComposing || e.key === 'Process' || e.key === 'Unidentified') return;
    const modifiers: KeyModifiers = {
      ctrl: e.ctrlKey,
      alt: e.altKey,
      shift: e.shiftKey,
      meta: e.metaKey,
    };
    const held: HeldKey = { code: e.code, key: e.key, modifiers };
    if (down) {
      this.heldKeys.set(e.code, held);
    } else {
      this.heldKeys.delete(e.code);
    }
    const op = down && !e.repeat ? clipboardShortcut(e) : null;
    if (op === 'paste' && !this.pendingPaste) {
      // Leave the default action alone so the browser fires `paste` with the local clipboard;
      // the chord is forwarded once that text is queued ahead of it.
      this.pendingPaste = {
        key: held,
        queued: [],
        timer: window.setTimeout(() => this.finishOrderedPaste(null), PASTE_EVENT_WAIT_MS),
      };
      return;
    }
    e.preventDefault();
    const ev: InputEventMsg = { kind: 'key', code: e.code, key: e.key, down, modifiers };
    if (this.pendingPaste) {
      // Keep every later key behind the deferred paste keydown.
      this.pendingPaste.queued.push(ev);
      return;
    }
    this.emitInput(ev);
    if (op === 'copy' || op === 'cut') {
      // Queued behind the forwarded chord on the host; the reply arrives as `clipboard_data`.
      this.send({ type: 'clipboard_get' });
    }
  }

  private readonly onPasteEvent = (e: ClipboardEvent): void => {
    if (!this.pendingPaste) return;
    e.preventDefault();
    this.finishOrderedPaste(e.clipboardData?.getData('text/plain') ?? null);
  };

  private finishOrderedPaste(text: string | null): void {
    const pending = this.pendingPaste;
    if (!pending) return;
    this.pendingPaste = null;
    window.clearTimeout(pending.timer);
    if (this.disposed || !this.enabled) return;
    if (text) this.send({ type: 'clipboard_set', text });
    const { code, key, modifiers } = pending.key;
    this.emitInput({ kind: 'key', code, key, down: true, modifiers });
    for (const ev of pending.queued) this.emitInput(ev);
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
    this.clearCoalesceTimer();
    this.pendingAbsMove = null;
    this.pendingRelMove = null;
    this.pendingScroll = null;
    window.removeEventListener('blur', this.onWindowBlur);
    window.removeEventListener('paste', this.onPasteEvent, true);
    this.finishOrderedPaste(null);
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
