import { ScrollAxis, TouchGestures } from './touch';
import type { Point, Viewport } from './viewport';

export type InputMode = 'trackpad' | 'direct' | 'mouse';

export interface KeyModifiers {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
}

export type Modifier = keyof KeyModifiers;
export type MouseButton = 'left' | 'right' | 'middle';

export type InputEventMsg =
  | { kind: 'mouse_move_abs'; x: number; y: number; display_id?: string }
  | { kind: 'mouse_move_rel'; dx: number; dy: number }
  | {
      kind: 'mouse_button';
      button: MouseButton;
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

export interface InputHooks {
  /** The user tried to control the PC, but this device may only watch at the moment. */
  blocked: () => void;
  /** A click, a drag or an on-screen key was completed. */
  acted: () => void;
  /** All keys and buttons were let go, also the modifiers of the on-screen key row. */
  released: () => void;
}

export interface InputHost {
  os: string;
  clipboard: boolean;
}

interface HeldKey {
  code: string;
  key: string;
  modifiers: KeyModifiers;
}

const NO_MODIFIERS: KeyModifiers = { ctrl: false, alt: false, shift: false, meta: false };

const MODIFIER_KEYS: Record<Modifier, { code: string; key: string }> = {
  ctrl: { code: 'ControlLeft', key: 'Control' },
  alt: { code: 'AltLeft', key: 'Alt' },
  shift: { code: 'ShiftLeft', key: 'Shift' },
  meta: { code: 'MetaLeft', key: 'Meta' },
};
const MODIFIERS = Object.keys(MODIFIER_KEYS) as Modifier[];

/** Safety net for browsers that do not fire `paste` outside editable elements. */
const PASTE_EVENT_WAIT_MS = 100;
/** One click of a mouse wheel in the units of `mouse_scroll`, on every host. */
const NOTCH = 40;
/** Scroll units per CSS pixel that two fingers travel. */
const TOUCH_SCROLL = 1.8;
/** Length of one `text` event; the host accepts 64 KiB. */
const MAX_TEXT_EVENT = 8000;
/** In direct touch, taps further than this beside the picture do nothing (CSS px). */
const DIRECT_MARGIN = 24;
/** In direct touch, a second tap this soon and this close (CSS px) makes a double click. */
const DOUBLE_TAP_MS = 500;
const DOUBLE_TAP_SLOP = 24;

/** 한/영: `HangulMode` key, the dedicated key (`Lang1`), or right Alt unless it is AltGr. */
export function isImeToggleKey(e: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'metaKey'>): boolean {
  return (
    e.key === 'HangulMode' ||
    e.code === 'HangulMode' ||
    e.code === 'Lang1' ||
    (e.code === 'AltRight' && e.key !== 'AltGraph' && !e.ctrlKey && !e.metaKey)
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

function clamp01(v: number): number {
  return Math.max(0, Math.min(1, v));
}

/** Wheel movement in `mouse_scroll` units. */
function wheelUnits(e: WheelEvent): Point {
  // 120 per wheel click in every browser, while `deltaY` depends on the system.
  const legacy = e as WheelEvent & { wheelDeltaX?: number; wheelDeltaY?: number };
  if (legacy.wheelDeltaX || legacy.wheelDeltaY) {
    const k = -NOTCH / 120;
    return { x: (legacy.wheelDeltaX ?? 0) * k, y: (legacy.wheelDeltaY ?? 0) * k };
  }
  const unit = e.deltaMode === 1 ? NOTCH / 3 : e.deltaMode === 2 ? NOTCH * 10 : 1;
  return { x: e.deltaX * unit, y: e.deltaY * unit };
}

export class InputController {
  private mode: InputMode = 'trackpad';
  private sensitivity = 1.4;
  private displayId: string | undefined;
  private enabled = true;
  private linkUp = true;
  private disposed = false;

  /** The mouse pointer of the PC as far as this device moved it (picture point). */
  private cursor: Point = { x: 0.5, y: 0.5 };
  /** The drawn pointer is for fingers; a real mouse has its own. */
  private pointer: 'touch' | 'mouse' = 'touch';
  private cursorShown: boolean | null = null;

  // Everything that is held down on the PC, so that nothing stays stuck there.
  private heldKeys = new Map<string, HeldKey>();
  private heldButtons = new Set<MouseButton>();
  /** Modifiers held by the on-screen key row. */
  private latched: KeyModifiers = NO_MODIFIERS;

  // Paste chord held back until the browser's `paste` event hands over the local clipboard
  private pendingPaste: { key: HeldKey; queued: InputEventMsg[]; timer: number } | null = null;

  private readonly touch: TouchGestures;
  private lastTouchMs = -Infinity;
  private pinch: { zoom: number; anchor: Point } | null = null;
  /** The last tap in direct touch: where the finger was, and the picture point that was clicked. */
  private lastTap: { at: Point; point: Point; time: number } | null = null;
  private pasteModifier: Modifier = 'ctrl';
  private clipboardAllowed = true;

  // Leading-edge + 8ms trailing coalescing for high-frequency pointer/scroll events
  private lastMoveSentMs = 0;
  private pendingAbsMove: { x: number; y: number; display_id?: string } | null = null;
  private pendingRelMove: { dx: number; dy: number } | null = null;
  private pendingScroll: { dx: number; dy: number } | null = null;
  private coalesceTimer: number | null = null;

  constructor(
    private readonly stageEl: HTMLElement,
    private readonly view: Viewport,
    private readonly cursorEl: HTMLElement,
    private readonly send: SendControlFn,
    private readonly hooks: InputHooks,
  ) {
    this.touch = new TouchGestures(stageEl, {
      down: () => this.onFingerDown(),
      move: (from, to) => this.onFingerMove(from, to),
      tap: (at) => this.clickAt('left', at),
      twoFingerTap: (at) => this.clickAt('right', at),
      dragStart: (at) => this.onDragStart(at),
      dragEnd: (at) => this.releaseButton('left', this.touchPoint(at) ?? this.cursor),
      scrollStart: (at) => this.onScrollStart(at),
      scroll: (dx, dy, axis) => this.onFingerScroll(dx, dy, axis),
      pinchStart: (centre) => {
        const anchor = view.pointAt(centre);
        this.pinch = anchor && { zoom: view.zoomLevel, anchor };
      },
      pinch: (scale, centre) => {
        if (this.pinch) view.zoomTo(this.pinch.zoom * scale, this.pinch.anchor, centre);
      },
      settle: () => {
        view.settle();
        this.bringCursorIntoView();
      },
    });
    this.bindMouse();
    this.updateCursorUi();
    window.addEventListener('blur', this.onLeave);
    window.addEventListener('pagehide', this.onLeave);
    document.addEventListener('visibilitychange', this.onVisibility);
    window.addEventListener('paste', this.onPasteEvent, true);
  }

  setMode(mode: InputMode): void {
    this.mode = mode;
    if (mode !== 'mouse' && document.pointerLockElement === this.stageEl) {
      document.exitPointerLock();
    }
    this.updateCursorUi();
  }

  setSensitivity(val: number): void {
    this.sensitivity = Number.isFinite(val) ? Math.max(0.4, Math.min(4.0, val)) : 1.4;
  }

  setDisplayId(id: string | undefined): void {
    this.displayId = id;
  }

  setHost({ os, clipboard }: InputHost): void {
    this.pasteModifier = os === 'macos' ? 'meta' : 'ctrl';
    this.clipboardAllowed = clipboard;
  }

  /** Whether this device may control the PC at the moment. */
  setEnabled(enabled: boolean): void {
    if (enabled === this.enabled) return;
    if (!enabled) this.releaseHeld();
    this.enabled = enabled;
    this.updateCursorUi();
  }

  /**
   * Without a link nothing can be sent. The host lets go of everything this session held, so the
   * keys and buttons are only forgotten here.
   */
  setLinkUp(up: boolean): void {
    if (!up) this.forgetHeld();
    this.linkUp = up;
  }

  /** The host has already released what this device held. */
  forgetHeld(): void {
    this.touch.cancel();
    this.dropPendingPaste();
    this.clearCoalesceTimer();
    this.pendingAbsMove = null;
    this.pendingRelMove = null;
    this.pendingScroll = null;
    this.heldKeys.clear();
    this.heldButtons.clear();
    this.latched = NO_MODIFIERS;
    this.hooks.released();
  }

  /** Lets go of every key and button on the PC. */
  releaseHeld(): void {
    this.finishOrderedPaste(null);
    for (const { code, key } of this.heldKeys.values()) this.emitKey(code, key, false, NO_MODIFIERS);
    this.heldKeys.clear();
    for (const mod of MODIFIERS) this.latch(mod, false);
    for (const button of [...this.heldButtons]) this.releaseButton(button, this.cursor);
    this.hooks.released();
  }

  releaseModifiers(mods: KeyModifiers): void {
    // Ctrl and Alt always: the hotkey that calls this may have hidden their keyup.
    const release: KeyModifiers = { ...mods, ctrl: true, alt: true };
    for (const mod of MODIFIERS) {
      const { code, key } = MODIFIER_KEYS[mod];
      if (!release[mod] && !this.heldKeys.has(code)) continue;
      this.heldKeys.delete(code);
      this.emitKey(code, key, false, NO_MODIFIERS);
    }
    for (const code of ['ControlRight', 'AltRight', 'ShiftRight', 'MetaRight']) {
      const held = this.heldKeys.get(code);
      if (!held) continue;
      this.heldKeys.delete(code);
      this.emitKey(code, held.key, false, NO_MODIFIERS);
    }
  }

  private readonly onLeave = (): void => this.releaseHeld();

  private readonly onVisibility = (): void => {
    if (document.visibilityState === 'hidden') this.releaseHeld();
  };

  // --- Sending --------------------------------------------------------------------------------

  private canSend(): boolean {
    return this.enabled && this.linkUp && !this.disposed;
  }

  /** Same as `canSend`, and explains to the user why nothing happens. */
  private mayControl(): boolean {
    if (!this.enabled && this.linkUp && !this.disposed) this.hooks.blocked();
    return this.canSend();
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
      if (!this.canSend()) return;
      this.flushCoalescedMoves(true);
    }, delay);
  }

  private emitInput(event: InputEventMsg): void {
    if (!this.canSend()) return;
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

  private emitKey(code: string, key: string, down: boolean, modifiers: KeyModifiers): void {
    this.emitInput({ kind: 'key', code, key, down, modifiers });
  }

  // --- Pointer --------------------------------------------------------------------------------

  /** Call when the zoom, the size of the stage or the cursor changed. */
  updateCursorUi(): void {
    const show = this.enabled && this.pointer === 'touch' && this.mode !== 'direct';
    if (show !== this.cursorShown) {
      this.cursorShown = show;
      this.cursorEl.style.display = show ? 'block' : 'none';
    }
    if (!show) return;
    const p = this.view.toStage(this.cursor);
    this.cursorEl.style.transform = `translate3d(${p.x}px, ${p.y}px, 0)`;
  }

  /** After the visible part changed: pans a zoomed picture to the pointer of the PC. */
  followCursor(): void {
    this.view.reveal(this.cursor);
  }

  private setPointer(pointer: 'touch' | 'mouse'): void {
    if (this.pointer === pointer) return;
    this.pointer = pointer;
    this.updateCursorUi();
  }

  private movePointer(to: Point): void {
    this.cursor = to;
    this.updateCursorUi();
    this.emitInput({ kind: 'mouse_move_abs', x: to.x, y: to.y, display_id: this.displayId });
  }

  /** The drawn pointer must be visible before it can be used, even after panning somewhere else. */
  private bringCursorIntoView(): void {
    this.cursor = this.view.nearestVisible(this.cursor);
    this.updateCursorUi();
  }

  private emitButton(button: MouseButton, down: boolean, at: Point | null): void {
    this.emitInput({
      kind: 'mouse_button',
      button,
      down,
      ...(at ? { x: at.x, y: at.y, display_id: this.displayId } : {}),
    });
  }

  private pressButton(button: MouseButton, at: Point | null): void {
    this.heldButtons.add(button);
    this.emitButton(button, true, at);
  }

  private releaseButton(button: MouseButton, at: Point | null): void {
    if (!this.heldButtons.delete(button)) return;
    this.emitButton(button, false, at);
    this.hooks.acted();
  }

  // --- Fingers --------------------------------------------------------------------------------

  /** Where a touch acts: at the finger in direct touch, otherwise at the drawn pointer. */
  private touchPoint(at: Point): Point | null {
    if (this.mode !== 'direct') return this.cursor;
    const p = this.view.pointAt(at);
    if (!p) return null;
    const beside = Math.max(
      Math.max(-p.x, p.x - 1) * this.view.paintedWidth,
      Math.max(-p.y, p.y - 1) * this.view.paintedHeight,
    );
    return beside > DIRECT_MARGIN ? null : { x: clamp01(p.x), y: clamp01(p.y) };
  }

  private onFingerDown(): void {
    this.lastTouchMs = performance.now();
    this.view.measure();
    this.setPointer('touch');
    if (this.mode !== 'direct') this.bringCursorIntoView();
  }

  private onFingerMove(from: Point, to: Point): void {
    this.lastTouchMs = performance.now();
    if (!this.canSend()) {
      // Nothing to control: one finger looks around in a zoomed picture.
      this.view.panBy(to.x - from.x, to.y - from.y);
      return;
    }
    if (this.mode === 'direct') {
      const p = this.view.pointInPicture(to);
      if (p) this.movePointer(p);
      return;
    }
    const w = this.view.paintedWidth;
    const h = this.view.paintedHeight;
    if (w <= 0 || h <= 0) return;
    this.cursor = {
      x: clamp01(this.cursor.x + ((to.x - from.x) * this.sensitivity) / w),
      y: clamp01(this.cursor.y + ((to.y - from.y) * this.sensitivity) / h),
    };
    this.view.reveal(this.cursor);
    this.movePointer(this.cursor);
  }

  private clickAt(button: MouseButton, at: Point): void {
    this.lastTouchMs = performance.now();
    if (!this.mayControl()) return;
    let p = this.touchPoint(at);
    if (!p) return;
    if (this.mode === 'direct' && button === 'left') p = this.sameSpot(at, p);
    this.cursor = p;
    this.pressButton(button, p);
    this.releaseButton(button, p);
  }

  /** A finger never hits the same spot twice, but the PC only sees a double click if it does. */
  private sameSpot(at: Point, point: Point): Point {
    const now = performance.now();
    const last = this.lastTap;
    const again =
      last !== null &&
      now - last.time < DOUBLE_TAP_MS &&
      Math.hypot(at.x - last.at.x, at.y - last.at.y) < DOUBLE_TAP_SLOP;
    this.lastTap = again ? { ...last, time: now } : { at, point, time: now };
    return this.lastTap.point;
  }

  private onDragStart(at: Point): void {
    if (!this.mayControl()) return;
    const p = this.touchPoint(at);
    if (!p) return;
    this.cursor = p;
    this.pressButton('left', p);
    navigator.vibrate?.(12);
  }

  private onScrollStart(at: Point): void {
    // The PC scrolls what is under its pointer.
    const p = this.mode === 'direct' && this.canSend() ? this.touchPoint(at) : null;
    if (p) this.movePointer(p);
  }

  private onFingerScroll(dx: number, dy: number, axis: ScrollAxis): void {
    this.lastTouchMs = performance.now();
    // A zoomed picture moves first; the PC scrolls once its edge is reached.
    const rest = this.view.panBy(dx, dy);
    this.scroll(
      axis === 'y' ? 0 : -rest.x * TOUCH_SCROLL,
      axis === 'x' ? 0 : -rest.y * TOUCH_SCROLL,
    );
  }

  private scroll(dx: number, dy: number): void {
    if (dx !== 0 || dy !== 0) this.emitInput({ kind: 'mouse_scroll', dx, dy });
  }

  // --- Mouse ----------------------------------------------------------------------------------

  private isLocked(): boolean {
    return document.pointerLockElement === this.stageEl;
  }

  private mousePoint(e: MouseEvent): Point | null {
    return this.isLocked() ? null : this.view.pointInPicture({ x: e.clientX, y: e.clientY });
  }

  private readonly onMouseMove = (e: MouseEvent): void => {
    if (!this.canSend()) return;
    // Outside of the stage only a drag that started on it goes on.
    if (this.heldButtons.size === 0 && !this.stageEl.contains(e.target as Node | null)) return;
    if (this.mode === 'mouse' && this.isLocked()) {
      this.emitInput({ kind: 'mouse_move_rel', dx: e.movementX, dy: e.movementY });
      return;
    }
    if (performance.now() - this.lastTouchMs < 500) return;
    const p = this.mousePoint(e);
    if (!p) return;
    this.setPointer('mouse');
    this.movePointer(p);
  };

  private readonly onMouseUp = (e: MouseEvent): void => {
    const button = buttonOf(e);
    if (!button || !this.heldButtons.has(button)) return;
    this.releaseButton(button, this.mousePoint(e));
  };

  private bindMouse(): void {
    const stage = this.stageEl;
    stage.addEventListener('contextmenu', (e) => e.preventDefault());
    stage.addEventListener('mouseenter', () => this.view.measure());
    // On the window, so that a drag that leaves the stage keeps going and ends properly.
    window.addEventListener('mousemove', this.onMouseMove);
    window.addEventListener('mouseup', this.onMouseUp);

    stage.addEventListener('mousedown', (e) => {
      const button = buttonOf(e);
      // Back and forward would leave this page, the middle button would start to auto-scroll.
      if (button !== 'left') e.preventDefault();
      if (!button || !this.mayControl()) return;
      this.view.measure();
      const p = this.mousePoint(e);
      if (this.mode === 'mouse' && !this.isLocked()) this.lockPointer();
      this.pressButton(button, p);
    });

    stage.addEventListener(
      'wheel',
      (e) => {
        e.preventDefault();
        const ctrlHeld = this.heldKeys.has('ControlLeft') || this.heldKeys.has('ControlRight');
        if (e.ctrlKey && !ctrlHeld) {
          // A pinch on a laptop trackpad arrives as Ctrl+wheel without a Ctrl key.
          const at = { x: e.clientX, y: e.clientY };
          const anchor = this.view.pointAt(at);
          if (anchor) this.view.zoomTo(this.view.zoomLevel * Math.exp(-e.deltaY * 0.01), anchor, at);
          if (e.deltaY > 0) this.view.settle();
          return;
        }
        if (!this.mayControl()) return;
        const units = wheelUnits(e);
        this.scroll(units.x, units.y);
      },
      { passive: false },
    );
  }

  private lockPointer(): void {
    // Newer browsers return a promise that fails when the user has just pressed Esc.
    const locking: unknown = this.stageEl.requestPointerLock?.();
    if (locking instanceof Promise) locking.catch(() => {});
  }

  // --- Keyboard -------------------------------------------------------------------------------

  handleKeyEvent(e: KeyboardEvent, down: boolean): void {
    if (this.disposed || !this.linkUp) return;
    if (!e.isTrusted) {
      // The iOS app announces the keys of its menu as events, but never the modifiers themselves.
      e.preventDefault();
      const mods = { ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey, meta: e.metaKey };
      if (down) this.pressChord(e.code, e.key, mods);
      return;
    }
    if (!this.enabled) {
      if (down && !e.repeat && !isModifierKey(e.key)) this.hooks.blocked();
      return;
    }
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
    if (this.handleAltGr(e, down)) return;
    const modifiers: KeyModifiers = {
      ctrl: e.ctrlKey || this.latched.ctrl,
      alt: e.altKey || this.latched.alt,
      shift: e.shiftKey || this.latched.shift,
      meta: e.metaKey || this.latched.meta,
    };
    const held: HeldKey = { code: e.code, key: e.key, modifiers };
    if (down) {
      this.heldKeys.set(e.code, held);
    } else {
      // Pressed elsewhere, or the host let go of it when the link dropped.
      if (!this.heldKeys.delete(e.code)) return;
      if (e.code === 'MetaLeft' || e.code === 'MetaRight') this.releaseKeysHiddenByMeta();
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
    if (!down && !isModifierKey(e.key)) this.hooks.acted();
  }

  /**
   * AltGr only chooses a character here. The PC may have another keyboard layout, so it gets the
   * character as text and never the key itself. Returns true when nothing else is to be done.
   */
  private handleAltGr(e: KeyboardEvent, down: boolean): boolean {
    if (e.key === 'AltGraph') {
      e.preventDefault();
      // Windows browsers report a left Ctrl right before AltGr.
      if (down && this.heldKeys.delete('ControlLeft')) {
        this.emitKey('ControlLeft', 'Control', false, NO_MODIFIERS);
      }
      return true;
    }
    // A key that went down before AltGr still has to be released.
    if (!e.getModifierState('AltGraph') || this.heldKeys.has(e.code)) return false;
    const isCharacter = [...e.key].length === 1;
    if (!isCharacter && e.key !== 'Dead' && e.code !== 'ControlLeft') return false;
    e.preventDefault();
    if (down && isCharacter) {
      const ev: InputEventMsg = { kind: 'text', text: e.key };
      if (this.pendingPaste) this.pendingPaste.queued.push(ev);
      else this.emitInput(ev);
    }
    return true;
  }

  /** Browsers on a Mac do not report the keyup of a key that was pressed together with Cmd. */
  private releaseKeysHiddenByMeta(): void {
    for (const { code, key } of [...this.heldKeys.values()]) {
      if (isModifierKey(key)) continue;
      this.heldKeys.delete(code);
      this.emitKey(code, key, false, NO_MODIFIERS);
    }
  }

  private readonly onPasteEvent = (e: ClipboardEvent): void => {
    if (!this.pendingPaste) return;
    e.preventDefault();
    this.finishOrderedPaste(e.clipboardData?.getData('text/plain') ?? null);
  };

  private dropPendingPaste(): void {
    if (!this.pendingPaste) return;
    window.clearTimeout(this.pendingPaste.timer);
    this.pendingPaste = null;
  }

  private finishOrderedPaste(text: string | null): void {
    const pending = this.pendingPaste;
    if (!pending) return;
    this.dropPendingPaste();
    if (!this.canSend()) return;
    if (text) this.send({ type: 'clipboard_set', text });
    const { code, key, modifiers } = pending.key;
    this.emitInput({ kind: 'key', code, key, down: true, modifiers });
    for (const ev of pending.queued) this.emitInput(ev);
  }

  isLatched(mod: Modifier): boolean {
    return this.latched[mod];
  }

  /** Holds a modifier down on the PC for the on-screen key row, or lets it go. */
  latch(mod: Modifier, down: boolean): void {
    if (this.latched[mod] === down || (down && !this.mayControl())) return;
    this.latched = { ...this.latched, [mod]: down };
    const { code, key } = MODIFIER_KEYS[mod];
    this.emitKey(code, key, down, this.latched);
  }

  toggleIme(): void {
    if (this.mayControl()) this.emitInput({ kind: 'ime_toggle' });
  }

  /** Presses and releases one key, together with modifiers that are not held already. */
  tapKey(code: string, key: string, mods: Partial<KeyModifiers> = {}): void {
    if (!this.mayControl()) return;
    const extra = MODIFIERS.filter(
      (m) => mods[m] && !this.latched[m] && MODIFIER_KEYS[m].code !== code,
    );
    const modifiers: KeyModifiers = { ...this.latched };
    for (const m of extra) modifiers[m] = true;
    for (const m of extra) {
      this.emitKey(MODIFIER_KEYS[m].code, MODIFIER_KEYS[m].key, true, modifiers);
    }
    if (code) {
      this.emitKey(code, key, true, modifiers);
      this.emitKey(code, key, false, modifiers);
    }
    for (const m of extra.reverse()) {
      this.emitKey(MODIFIER_KEYS[m].code, MODIFIER_KEYS[m].key, false, this.latched);
    }
    this.hooks.acted();
  }

  /** `tapKey` for shortcuts: after copying, the PC is asked for what is on its clipboard now. */
  pressChord(code: string, key: string, mods: Partial<KeyModifiers>): void {
    if (!this.mayControl()) return;
    const op = clipboardShortcut({
      code,
      ctrlKey: Boolean(mods.ctrl) || this.latched.ctrl,
      metaKey: Boolean(mods.meta) || this.latched.meta,
      altKey: Boolean(mods.alt) || this.latched.alt,
    });
    this.tapKey(code, key, mods);
    if (op === 'copy' || op === 'cut') this.send({ type: 'clipboard_get' });
  }

  /** Runs a shortcut such as `Ctrl+Shift+T`. */
  sendShortcut(combo: string): void {
    const { mods, code, key } = parseShortcut(combo);
    this.pressChord(code, key, mods);
  }

  /** Pastes text of this device into the program on the PC. */
  pasteText(text: string): void {
    if (!text || !this.mayControl()) return;
    if (!this.clipboardAllowed) {
      this.typeText(text);
      return;
    }
    this.send({ type: 'clipboard_set', text });
    this.tapKey('KeyV', 'v', { [this.pasteModifier]: true });
  }

  typeText(text: string): void {
    if (!text || !this.mayControl()) return;
    for (let i = 0; i < text.length; i += MAX_TEXT_EVENT) {
      this.emitInput({ kind: 'text', text: text.slice(i, i + MAX_TEXT_EVENT) });
    }
  }

  dispose(): void {
    this.releaseHeld();
    this.disposed = true;
    this.touch.dispose();
    this.clearCoalesceTimer();
    this.pendingAbsMove = null;
    this.pendingRelMove = null;
    this.pendingScroll = null;
    window.removeEventListener('mousemove', this.onMouseMove);
    window.removeEventListener('mouseup', this.onMouseUp);
    window.removeEventListener('blur', this.onLeave);
    window.removeEventListener('pagehide', this.onLeave);
    document.removeEventListener('visibilitychange', this.onVisibility);
    window.removeEventListener('paste', this.onPasteEvent, true);
    if (this.isLocked()) document.exitPointerLock();
  }
}

function buttonOf(e: MouseEvent): MouseButton | null {
  return (['left', 'middle', 'right'] as const)[e.button] ?? null;
}

function isModifierKey(key: string): boolean {
  return key === 'Control' || key === 'Alt' || key === 'Shift' || key === 'Meta' || key === 'AltGraph';
}

// --- Key names ----------------------------------------------------------------------------------

const NAMED_KEYS: Record<string, string> = {
  esc: 'Escape',
  escape: 'Escape',
  tab: 'Tab',
  enter: 'Enter',
  return: 'Enter',
  space: 'Space',
  del: 'Delete',
  delete: 'Delete',
  ins: 'Insert',
  insert: 'Insert',
  backspace: 'Backspace',
  home: 'Home',
  end: 'End',
  pgup: 'PageUp',
  pageup: 'PageUp',
  pgdn: 'PageDown',
  pagedown: 'PageDown',
  up: 'ArrowUp',
  arrowup: 'ArrowUp',
  down: 'ArrowDown',
  arrowdown: 'ArrowDown',
  left: 'ArrowLeft',
  arrowleft: 'ArrowLeft',
  right: 'ArrowRight',
  arrowright: 'ArrowRight',
};

const MODIFIER_NAMES: Record<string, Modifier> = {
  ctrl: 'ctrl',
  control: 'ctrl',
  alt: 'alt',
  option: 'alt',
  shift: 'shift',
  meta: 'meta',
  win: 'meta',
  cmd: 'meta',
  super: 'meta',
};

/** US layout: the characters of each key without and with Shift. */
const SYMBOL_KEYS: Array<[plain: string, shifted: string, code: string]> = [
  ['`', '~', 'Backquote'],
  ['1', '!', 'Digit1'],
  ['2', '@', 'Digit2'],
  ['3', '#', 'Digit3'],
  ['4', '$', 'Digit4'],
  ['5', '%', 'Digit5'],
  ['6', '^', 'Digit6'],
  ['7', '&', 'Digit7'],
  ['8', '*', 'Digit8'],
  ['9', '(', 'Digit9'],
  ['0', ')', 'Digit0'],
  ['-', '_', 'Minus'],
  ['=', '+', 'Equal'],
  ['[', '{', 'BracketLeft'],
  [']', '}', 'BracketRight'],
  ['\\', '|', 'Backslash'],
  [';', ':', 'Semicolon'],
  ["'", '"', 'Quote'],
  [',', '<', 'Comma'],
  ['.', '>', 'Period'],
  ['/', '?', 'Slash'],
];

export interface CharKey {
  code: string;
  shift: boolean;
}

const CHAR_KEYS = new Map<string, CharKey>([
  [' ', { code: 'Space', shift: false }],
  ['\n', { code: 'Enter', shift: false }],
  ['\t', { code: 'Tab', shift: false }],
]);
for (const [plain, shifted, code] of SYMBOL_KEYS) {
  CHAR_KEYS.set(plain, { code, shift: false });
  CHAR_KEYS.set(shifted, { code, shift: true });
}
for (const ch of 'abcdefghijklmnopqrstuvwxyz') {
  const code = `Key${ch.toUpperCase()}`;
  CHAR_KEYS.set(ch, { code, shift: false });
  CHAR_KEYS.set(ch.toUpperCase(), { code, shift: true });
}

/** The key of a US keyboard that types this character. */
export function keyForChar(ch: string): CharKey | null {
  return CHAR_KEYS.get(ch) ?? null;
}

export interface Shortcut {
  mods: KeyModifiers;
  /** Empty when the text names no key that the hosts know. */
  code: string;
  key: string;
}

export function parseShortcut(combo: string): Shortcut {
  const mods: KeyModifiers = { ...NO_MODIFIERS };
  let main = '';
  // A trailing "+" is the key itself: "Ctrl++".
  const parts = combo.replace(/\+\s*\+\s*$/, '+Plus').split('+');
  for (const part of parts.map((p) => p.trim()).filter(Boolean)) {
    const mod = MODIFIER_NAMES[part.toLowerCase()];
    if (mod) mods[mod] = true;
    else main = part;
  }
  if (!main) return { mods, code: '', key: '' };
  const lower = main.toLowerCase();
  const fKey = /^f([1-9]|1[0-2])$/.test(lower) ? lower.toUpperCase() : '';
  const named = NAMED_KEYS[lower] ?? fKey;
  if (named) return { mods, code: named, key: named };
  const char = keyForChar(lower === 'plus' ? '=' : lower);
  return { mods, code: char?.code ?? '', key: main };
}
