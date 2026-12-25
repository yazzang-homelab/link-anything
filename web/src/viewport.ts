export type ScaleMode = 'fit' | 'fill' | 'stretch';

export interface Point {
  x: number;
  y: number;
}

interface Box extends Point {
  w: number;
  h: number;
}

/** Below this the picture counts as not zoomed. */
const ZOOM_EPSILON = 0.03;
/** The PC screen may be enlarged until one of its pixels covers this many CSS pixels. */
const MAX_PIXEL_SCALE = 1.5;

function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

/**
 * Where the streamed picture sits on the stage, including the zoom and pan of the user.
 *
 * `measure()` is the only method that reads the layout. Everything that runs per pointer event works
 * on the numbers it cached.
 *
 * "Picture points" are 0..1 in both directions, the way the host expects them.
 */
export class Viewport {
  /** The visible stage in client coordinates. */
  private stage: Box = { x: 0, y: 0, w: 0, h: 0 };
  /** The picture on the stage before zoom and pan. */
  private base: Box = { x: 0, y: 0, w: 0, h: 0 };
  private mediaW = 0;
  private mediaH = 0;
  private mode: ScaleMode = 'fit';
  private frameHeight = 0;
  private zoom = 1;
  private tx = 0;
  private ty = 0;
  /** The user pinched since the mode was chosen, so `fill` must not choose the zoom any more. */
  private zoomChosen = false;

  constructor(
    private readonly stageEl: HTMLElement,
    private readonly pictureEl: HTMLElement,
    private readonly onChange: () => void,
  ) {}

  /** Call when the stage may have moved or changed its size, not per pointer event. */
  measure(): void {
    const r = this.stageEl.getBoundingClientRect();
    const resized = r.width !== this.stage.w || r.height !== this.stage.h;
    const centre = resized ? this.centre() : null;
    this.stage = { x: r.left, y: r.top, w: r.width, h: r.height };
    if (resized) this.layOut(centre);
  }

  setMediaSize(width: number, height: number): void {
    if (width === this.mediaW && height === this.mediaH) return;
    this.mediaW = width;
    this.mediaH = height;
    this.layOut(null);
  }

  setMode(mode: ScaleMode): void {
    this.mode = mode;
    this.reset();
  }

  /**
   * Keeps the picture as large as on a stage of this height while the soft keyboard covers part of
   * it. 0 goes back to the real height.
   */
  setFrameHeight(height: number): void {
    if (height === this.frameHeight) return;
    this.frameHeight = height;
    this.pictureEl.style.height = height > 0 ? `${height}px` : '';
    this.layOut(this.centre());
  }

  get stageHeight(): number {
    return this.stage.h;
  }

  reset(): void {
    this.zoomChosen = false;
    this.zoom = 1;
    this.layOut(null);
  }

  get zoomLevel(): number {
    return this.zoom;
  }

  /** The painted picture in stage coordinates. */
  private rect(): Box {
    return {
      x: this.tx + this.base.x * this.zoom,
      y: this.ty + this.base.y * this.zoom,
      w: this.base.w * this.zoom,
      h: this.base.h * this.zoom,
    };
  }

  get paintedWidth(): number {
    return this.base.w * this.zoom;
  }

  get paintedHeight(): number {
    return this.base.h * this.zoom;
  }

  /** The picture point under a client position; outside of 0..1 on the empty border. */
  pointAt(client: Point): Point | null {
    const r = this.rect();
    if (r.w <= 0 || r.h <= 0) return null;
    return {
      x: (client.x - this.stage.x - r.x) / r.w,
      y: (client.y - this.stage.y - r.y) / r.h,
    };
  }

  /** Same as `pointAt`, moved to the closest point of the picture. */
  pointInPicture(client: Point): Point | null {
    const p = this.pointAt(client);
    return p && { x: clamp(p.x, 0, 1), y: clamp(p.y, 0, 1) };
  }

  /** Stage coordinates of a picture point. */
  toStage(point: Point): Point {
    const r = this.rect();
    return { x: r.x + point.x * r.w, y: r.y + point.y * r.h };
  }

  /** `point` while it is on the stage, otherwise the closest picture point well inside of it. */
  nearestVisible(point: Point): Point {
    const r = this.rect();
    const p = this.toStage(point);
    const { w, h } = this.stage;
    if (r.w <= 0 || r.h <= 0) return point;
    if (p.x > -1 && p.x < w + 1 && p.y > -1 && p.y < h + 1) return point;
    const m = this.margin();
    return {
      x: clamp((clamp(p.x, m.x, w - m.x) - r.x) / r.w, 0, 1),
      y: clamp((clamp(p.y, m.y, h - m.y) - r.y) / r.h, 0, 1),
    };
  }

  /** Zooms so that the picture point `anchor` lies under the client position `at`. */
  zoomTo(zoom: number, anchor: Point, at: Point): void {
    this.zoomChosen = true;
    this.zoom = clamp(zoom, 1, this.maxZoom());
    this.place(
      at.x - this.stage.x - anchor.x * this.base.w * this.zoom,
      at.y - this.stage.y - anchor.y * this.base.h * this.zoom,
    );
  }

  /** After a pinch: an almost unzoomed picture snaps back to its normal size. */
  settle(): void {
    if (this.zoom !== 1 && this.zoom < 1 + ZOOM_EPSILON) {
      this.zoom = 1;
      this.place(0, 0);
    }
  }

  /** Moves the picture and returns the part of the way that its edges did not allow. */
  panBy(dx: number, dy: number): Point {
    const before = this.rect();
    this.place(before.x + dx, before.y + dy);
    const after = this.rect();
    return { x: dx - (after.x - before.x), y: dy - (after.y - before.y) };
  }

  /** Moves a zoomed picture just enough to bring a picture point into view, away from the edges. */
  reveal(point: Point): void {
    const p = this.toStage(point);
    const m = this.margin();
    const dx = clamp(p.x, m.x, this.stage.w - m.x) - p.x;
    const dy = clamp(p.y, m.y, this.stage.h - m.y) - p.y;
    if (dx !== 0 || dy !== 0) this.panBy(dx, dy);
  }

  /** Distance that the pointer keeps from the edges of the stage while the picture can move. */
  private margin(): Point {
    return { x: Math.min(56, this.stage.w * 0.2), y: Math.min(56, this.stage.h * 0.25) };
  }

  /** The picture point in the middle of the stage. */
  private centre(): Point | null {
    const r = this.rect();
    if (r.w <= 0 || r.h <= 0) return null;
    return { x: (this.stage.w / 2 - r.x) / r.w, y: (this.stage.h / 2 - r.y) / r.h };
  }

  private boxHeight(): number {
    return this.frameHeight > 0 ? this.frameHeight : this.stage.h;
  }

  private coverZoom(): number {
    if (this.base.w <= 0 || this.base.h <= 0) return 1;
    return Math.max(this.stage.w / this.base.w, this.boxHeight() / this.base.h);
  }

  private maxZoom(): number {
    const pixel = this.mediaW > 0 ? this.base.w / this.mediaW : 1;
    return clamp(Math.max(4, MAX_PIXEL_SCALE / pixel, this.coverZoom() * 1.5), 4, 12);
  }

  private layOut(centre: Point | null): void {
    const w = this.stage.w;
    const h = this.boxHeight();
    if (this.mode === 'stretch' || this.mediaW <= 0 || this.mediaH <= 0) {
      this.base = { x: 0, y: 0, w, h };
    } else {
      const k = Math.min(w / this.mediaW, h / this.mediaH);
      const bw = this.mediaW * k;
      const bh = this.mediaH * k;
      this.base = { x: (w - bw) / 2, y: (h - bh) / 2, w: bw, h: bh };
    }
    if (this.mode === 'fill' && !this.zoomChosen) this.zoom = this.coverZoom();
    this.zoom = clamp(this.zoom, 1, this.maxZoom());
    const c = centre ?? { x: 0.5, y: 0.5 };
    this.place(
      this.stage.w / 2 - c.x * this.base.w * this.zoom,
      this.stage.h / 2 - c.y * this.base.h * this.zoom,
    );
  }

  /**
   * Puts the top left corner of the painted picture here. A direction in which the picture is
   * smaller than the stage stays centred; otherwise no edge may come inside the stage.
   */
  private place(left: number, top: number): void {
    const w = this.base.w * this.zoom;
    const h = this.base.h * this.zoom;
    const x = w <= this.stage.w ? (this.stage.w - w) / 2 : clamp(left, this.stage.w - w, 0);
    const y = h <= this.stage.h ? (this.stage.h - h) / 2 : clamp(top, this.stage.h - h, 0);
    this.tx = x - this.base.x * this.zoom;
    this.ty = y - this.base.y * this.zoom;
    const moved = this.zoom !== 1 || Math.abs(this.tx) > 0.01 || Math.abs(this.ty) > 0.01;
    this.pictureEl.style.transform = moved
      ? `translate(${this.tx}px, ${this.ty}px) scale(${this.zoom})`
      : '';
    this.onChange();
  }
}
