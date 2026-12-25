import type { Point } from './viewport';

/** A quick tap may wobble this far (CSS px). */
const TAP_SLOP = 8;
/** A finger that rests longer than `QUICK_TAP_MS` counts as moving after this distance. */
const STILL_SLOP = 4;
const QUICK_TAP_MS = 200;
const LONG_PRESS_MS = 400;
const TWO_FINGER_TAP_MS = 400;
/** Two fingers: change of their distance that makes a pinch, and travel that makes a scroll. */
const PINCH_START = 14;
const SCROLL_START = 8;
/** A scroll that starts this much steeper than it is wide stays vertical, and the other way round. */
const AXIS_LOCK_RATIO = 2.5;

export type ScrollAxis = 'x' | 'y' | 'both';

export interface TouchHandlers {
  /** The first finger went down. Nothing is decided yet. */
  down(at: Point): void;
  /** One finger moves, or drags after `dragStart`. */
  move(from: Point, to: Point): void;
  tap(at: Point): void;
  twoFingerTap(at: Point): void;
  /** The finger rested long enough to pick something up. */
  dragStart(at: Point): void;
  dragEnd(at: Point): void;
  scrollStart(at: Point): void;
  scroll(dx: number, dy: number, axis: ScrollAxis): void;
  pinchStart(centre: Point): void;
  /** `scale` is relative to `pinchStart`. */
  pinch(scale: number, centre: Point): void;
  /** Two fingers finished scrolling or pinching. */
  settle(): void;
}

type Phase =
  | 'idle'
  /** One finger is down; still a tap, a long press or a move. */
  | 'pending'
  | 'move'
  | 'drag'
  /** Two fingers are down; still a tap, a scroll or a pinch. */
  | 'pair'
  | 'scroll'
  | 'pinch'
  /** The gesture is over, but some fingers are still down. */
  | 'ignore';

function pointOf(t: Touch): Point {
  return { x: t.clientX, y: t.clientY };
}

function middle(a: Point, b: Point): Point {
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
}

function distance(a: Point, b: Point): number {
  return Math.hypot(a.x - b.x, a.y - b.y);
}

/**
 * Turns touches on the stage into gestures. Every gesture is decided once, from where the fingers
 * started, and keeps its meaning until all fingers are up. So a slow pinch does not scroll, and
 * lifting one of two fingers does not throw the mouse pointer.
 */
export class TouchGestures {
  private phase: Phase = 'idle';
  private firstId = 0;
  private secondId = 0;
  private start: Point = { x: 0, y: 0 };
  private last: Point = { x: 0, y: 0 };
  private startedAt = 0;
  private pairStartedAt = 0;
  private startMiddle: Point = { x: 0, y: 0 };
  private startDistance = 0;
  private axis: ScrollAxis = 'both';
  private longPress: number | null = null;

  constructor(
    private readonly el: HTMLElement,
    private readonly on: TouchHandlers,
  ) {
    el.addEventListener('touchstart', this.onStart, { passive: false });
    el.addEventListener('touchmove', this.onMove, { passive: false });
    el.addEventListener('touchend', this.onEnd, { passive: false });
    el.addEventListener('touchcancel', this.onCancel);
  }

  dispose(): void {
    this.cancel();
    this.el.removeEventListener('touchstart', this.onStart);
    this.el.removeEventListener('touchmove', this.onMove);
    this.el.removeEventListener('touchend', this.onEnd);
    this.el.removeEventListener('touchcancel', this.onCancel);
  }

  /** Forgets the running gesture without finishing it. */
  cancel(): void {
    this.clearLongPress();
    if (this.phase !== 'idle') this.phase = 'ignore';
  }

  private touches(e: TouchEvent): Touch[] {
    return Array.from(e.touches).filter((t) => this.el.contains(t.target as Node));
  }

  private clearLongPress(): void {
    if (this.longPress !== null) {
      window.clearTimeout(this.longPress);
      this.longPress = null;
    }
  }

  private readonly onStart = (e: TouchEvent): void => {
    e.preventDefault();
    const touches = this.touches(e);
    if (touches.length === 1) {
      this.beginOne(touches[0]);
    } else if (this.phase === 'drag' || this.phase === 'ignore') {
      // More fingers do not disturb a drag, and a finished gesture waits until all are up.
    } else if (touches.length === 2) {
      this.beginPair(touches[0], touches[1]);
    } else {
      this.clearLongPress();
      this.phase = 'ignore';
    }
  };

  private beginOne(t: Touch): void {
    this.clearLongPress();
    this.phase = 'pending';
    this.firstId = t.identifier;
    this.start = pointOf(t);
    this.last = this.start;
    this.startedAt = performance.now();
    this.on.down(this.start);
    this.longPress = window.setTimeout(() => {
      this.longPress = null;
      if (this.phase !== 'pending') return;
      this.phase = 'drag';
      this.on.dragStart(this.start);
    }, LONG_PRESS_MS);
  }

  private beginPair(a: Touch, b: Touch): void {
    this.clearLongPress();
    this.phase = 'pair';
    this.firstId = a.identifier;
    this.secondId = b.identifier;
    this.pairStartedAt = performance.now();
    this.startMiddle = middle(pointOf(a), pointOf(b));
    this.startDistance = distance(pointOf(a), pointOf(b));
    this.last = this.startMiddle;
  }

  private readonly onMove = (e: TouchEvent): void => {
    e.preventDefault();
    if (this.phase === 'idle' || this.phase === 'ignore') return;
    let first: Point | null = null;
    let second: Point | null = null;
    for (const t of Array.from(e.touches)) {
      if (t.identifier === this.firstId) first = pointOf(t);
      else if (t.identifier === this.secondId) second = pointOf(t);
    }
    if (!first) return;
    if (this.phase === 'pending' || this.phase === 'move' || this.phase === 'drag') {
      this.moveOne(first);
    } else if (second) {
      this.movePair(middle(first, second), distance(first, second));
    }
  };

  private moveOne(p: Point): void {
    if (this.phase === 'pending') {
      const far = distance(p, this.start);
      const rested = performance.now() - this.startedAt > QUICK_TAP_MS;
      if (far <= (rested ? STILL_SLOP : TAP_SLOP)) return;
      this.clearLongPress();
      this.phase = 'move';
    }
    // The first move starts from where the finger went down, so none of its way is lost.
    const from = this.last;
    this.last = p;
    this.on.move(from, p);
  }

  private movePair(centre: Point, spread: number): void {
    if (this.phase === 'pair') {
      const opened = Math.abs(spread - this.startDistance);
      const dx = Math.abs(centre.x - this.startMiddle.x);
      const dy = Math.abs(centre.y - this.startMiddle.y);
      const travelled = Math.hypot(dx, dy);
      if (opened > PINCH_START && opened > travelled) {
        this.phase = 'pinch';
        // Zooming starts from here, so that the picture does not jump by the threshold.
        this.startDistance = Math.max(1, spread);
        this.on.pinchStart(centre);
      } else if (travelled > SCROLL_START && travelled >= opened) {
        this.phase = 'scroll';
        this.axis = dy > dx * AXIS_LOCK_RATIO ? 'y' : dx > dy * AXIS_LOCK_RATIO ? 'x' : 'both';
        this.on.scrollStart(this.startMiddle);
      } else {
        return;
      }
    }
    if (this.phase === 'pinch') {
      this.on.pinch(spread / this.startDistance, centre);
    } else {
      const from = this.last;
      this.last = centre;
      this.on.scroll(centre.x - from.x, centre.y - from.y, this.axis);
    }
  }

  private readonly onEnd = (e: TouchEvent): void => {
    e.preventDefault();
    this.finish(e, true);
  };

  private readonly onCancel = (e: TouchEvent): void => {
    this.finish(e, false);
  };

  /** `completed` is false when the system took the touch away; then nothing is clicked. */
  private finish(e: TouchEvent, completed: boolean): void {
    this.clearLongPress();
    const left = this.touches(e);
    const allUp = left.length === 0;
    switch (this.phase) {
      case 'pending':
        if (completed && allUp) this.on.tap(this.start);
        break;
      case 'drag':
        // The dragging finger is still down when an extra one was lifted.
        if (left.some((t) => t.identifier === this.firstId)) return;
        this.on.dragEnd(this.last);
        break;
      case 'pair':
        if (completed && !allUp) return;
        if (completed && performance.now() - this.pairStartedAt <= TWO_FINGER_TAP_MS) {
          this.on.twoFingerTap(this.start);
        }
        break;
      case 'scroll':
      case 'pinch':
        this.on.settle();
        break;
      default:
        break;
    }
    this.phase = allUp ? 'idle' : 'ignore';
  }
}
