import { escapeHtml } from '../api';
import type { Translations } from '../i18n';
import { icon } from '../icons';

const HIDE_MS = 2400;
/** The bar appears when the mouse comes this close to the upper edge. */
const EDGE_PX = 36;

interface WebkitDocument {
  webkitFullscreenElement?: Element | null;
  webkitExitFullscreen?: () => void;
}

interface HudElements {
  shell: HTMLElement;
  bar: HTMLElement;
  /** Small handle at the edge that shows the bar again. */
  grabber: HTMLElement;
  pin: HTMLElement;
  /** Button of the toolbar that enters and leaves full screen. */
  toggle: HTMLElement;
}

/** Full screen, with a bar of controls that hides itself. */
export class FullscreenHud {
  private active = false;
  private revealed = false;
  private pinned = false;
  private hovered = false;
  private focused = false;
  private hideTimer: number | null = null;

  constructor(
    private readonly els: HudElements,
    private readonly tr: Translations,
    private readonly onChange: (active: boolean) => void,
  ) {
    document.addEventListener('fullscreenchange', this.onFullscreenChange);
    document.addEventListener('webkitfullscreenchange', this.onFullscreenChange);
    els.shell.addEventListener('mousemove', (e) => {
      if (this.active && e.clientY - els.shell.getBoundingClientRect().top <= EDGE_PX) this.reveal();
    });
    els.bar.addEventListener('mouseenter', () => {
      this.hovered = true;
      this.update();
    });
    els.bar.addEventListener('mouseleave', () => {
      this.hovered = false;
      this.reveal();
    });
    els.bar.addEventListener('focusin', () => {
      this.focused = true;
      this.update();
    });
    els.bar.addEventListener('focusout', () => {
      window.setTimeout(() => {
        if (els.bar.contains(document.activeElement)) return;
        this.focused = false;
        this.reveal();
      }, 120);
    });
    els.grabber.onclick = () => this.reveal();
    els.pin.onclick = () => {
      this.pinned = !this.pinned;
      this.reveal();
    };
    els.toggle.onclick = () => this.toggle();
    this.update();
  }

  get isActive(): boolean {
    return this.active;
  }

  dispose(): void {
    this.clearTimer();
    document.removeEventListener('fullscreenchange', this.onFullscreenChange);
    document.removeEventListener('webkitfullscreenchange', this.onFullscreenChange);
    if (nativeElement() === this.els.shell) exitNative();
  }

  toggle(): void {
    if (this.active) {
      if (nativeElement()) exitNative();
      this.set(false);
      return;
    }
    const shell = this.els.shell as HTMLElement & { webkitRequestFullscreen?: () => void };
    const request = shell.requestFullscreen ?? shell.webkitRequestFullscreen;
    // iPhones have no full screen for pages; the bar and the page layout still change.
    Promise.resolve(request?.call(shell))
      .catch(() => {})
      .finally(() => this.set(true));
  }

  private readonly onFullscreenChange = (): void => {
    const native = nativeElement() !== null;
    if (native !== this.active) this.set(native);
  };

  private set(active: boolean): void {
    if (active === this.active) return;
    this.active = active;
    this.hovered = false;
    this.focused = false;
    this.els.shell.classList.toggle('is-fullscreen', active);
    if (active) {
      this.reveal();
    } else {
      this.clearTimer();
      this.revealed = false;
      this.update();
    }
    this.onChange(active);
  }

  private clearTimer(): void {
    if (this.hideTimer !== null) window.clearTimeout(this.hideTimer);
    this.hideTimer = null;
  }

  private reveal(): void {
    if (!this.active) return;
    this.revealed = true;
    this.update();
    this.clearTimer();
    this.hideTimer = window.setTimeout(() => {
      this.revealed = false;
      this.update();
    }, HIDE_MS);
  }

  private update(): void {
    const { tr } = this;
    const { bar, grabber, pin, toggle } = this.els;
    const show = this.active && (this.revealed || this.pinned || this.hovered || this.focused);
    bar.classList.toggle('is-visible', show);
    bar.inert = !show;
    grabber.style.display = this.active && !show ? 'flex' : 'none';
    const pinLabel = this.pinned ? tr.unpinHud : tr.pinHud;
    pin.title = pinLabel;
    pin.setAttribute('aria-label', pinLabel);
    pin.setAttribute('aria-pressed', String(this.pinned));
    pin.classList.toggle('primary', this.pinned);
    toggle.innerHTML = `${icon(this.active ? 'minimize' : 'maximize', 14)} <span>${escapeHtml(this.active ? tr.exitFullscreen : tr.fullscreen)}</span>`;
  }
}

function nativeElement(): Element | null {
  return document.fullscreenElement ?? (document as WebkitDocument).webkitFullscreenElement ?? null;
}

function exitNative(): void {
  if (document.exitFullscreen) document.exitFullscreen().catch(() => {});
  else (document as WebkitDocument).webkitExitFullscreen?.();
}
