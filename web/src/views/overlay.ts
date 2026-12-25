import { escapeHtml } from '../api';
import type { LinkPhase } from '../connection';
import { fill, Translations } from '../i18n';
import { icon, IconName } from '../icons';
import type { CaptureState } from '../rtc';

export interface StageStatus {
  phase: LinkPhase;
  capture: CaptureState;
  captureDetail: string;
  /** A picture of the current connection is on the screen. */
  hasFrame: boolean;
}

interface Message {
  icon?: IconName;
  title: string;
  text?: string;
  /** Technical reason from the host. */
  detail?: string;
  /** Label of the button that connects now. */
  button?: string;
  retryAt?: number;
}

/** Until then a missing picture is normal. */
const FRAME_LATE_MS = 2500;
const FRAME_VERY_LATE_MS = 10000;

/** Explains over the picture why the PC cannot be seen or used right now. */
export class StageOverlay {
  private status: StageStatus | null = null;
  private liveSince = 0;
  private shown = '';
  private readonly timer: number;

  constructor(
    private readonly el: HTMLElement,
    private readonly hostName: string,
    private readonly tr: Translations,
    private readonly onConnect: () => void,
  ) {
    this.timer = window.setInterval(() => this.render(), 500);
  }

  dispose(): void {
    window.clearInterval(this.timer);
  }

  update(status: StageStatus): void {
    if (status.phase.kind === 'live' && this.status?.phase.kind !== 'live') {
      this.liveSince = performance.now();
    }
    this.status = status;
    this.render();
  }

  private render(): void {
    const message = this.status && this.describe(this.status);
    this.el.classList.toggle('is-on', message !== null);
    if (!message) {
      this.shown = '';
      return;
    }
    // Only the countdown changes every second; the rest stays, so that the button can be tapped.
    const key = JSON.stringify({ ...message, retryAt: undefined });
    if (key !== this.shown) {
      this.shown = key;
      this.el.innerHTML = `
        <div class="stage-card" role="status">
          ${message.icon ? `<span class="stage-card-icon">${icon(message.icon, 26)}</span>` : '<span class="waiting-spinner"></span>'}
          <strong>${escapeHtml(message.title)}</strong>
          ${message.text ? `<p>${escapeHtml(message.text)}</p>` : ''}
          ${message.detail ? `<p class="stage-card-detail">${escapeHtml(message.detail)}</p>` : ''}
          <p class="stage-card-count" aria-live="off" hidden></p>
          ${message.button ? `<button type="button" class="btn primary">${icon('refresh', 15)} ${escapeHtml(message.button)}</button>` : ''}
        </div>
      `;
      const button = this.el.querySelector('button');
      if (button) button.onclick = this.onConnect;
    }
    const count = this.el.querySelector<HTMLElement>('.stage-card-count')!;
    const seconds = message.retryAt
      ? Math.ceil((message.retryAt - performance.now()) / 1000)
      : 0;
    count.hidden = seconds < 1;
    count.textContent = seconds < 1 ? '' : fill(this.tr.retryIn, { s: seconds });
  }

  private describe(status: StageStatus): Message | null {
    const { tr } = this;
    const { phase } = status;
    switch (phase.kind) {
      case 'connecting':
        return { title: fill(tr.connectingTo, { name: this.hostName }) };
      case 'waiting':
      case 'retrying': {
        const retryAt = phase.kind === 'waiting' ? phase.retryAt : undefined;
        const button = tr.tryNow;
        if (phase.reason === 'offline') {
          return { icon: 'wifi', title: tr.noNetworkTitle, text: tr.noNetworkText, button, retryAt };
        }
        if (phase.reason === 'unreachable') {
          return { icon: 'power', title: tr.unreachableTitle, text: tr.unreachableText, button, retryAt };
        }
        return { title: tr.lostTitle, text: tr.lostText, button, retryAt };
      }
      case 'ended': {
        const button = tr.reconnect;
        if (phase.reason === 'revoked') {
          return { icon: 'shield', title: tr.revokedTitle, text: tr.revokedText, button };
        }
        if (phase.reason === 'remote_disabled') {
          return { icon: 'monitor', title: tr.remoteOffTitle, text: tr.remoteOffText, button };
        }
        return { icon: 'power', title: tr.kickedTitle, text: tr.kickedText, button };
      }
      default:
        return this.describePicture(status);
    }
  }

  private describePicture(status: StageStatus): Message | null {
    const { tr } = this;
    switch (status.capture) {
      case 'locked':
        return { icon: 'lock', title: tr.lockedTitle, text: tr.lockedText };
      case 'awaiting_permission':
        return { icon: 'monitor', title: tr.permissionTitle, text: tr.permissionText };
      case 'denied':
        return { icon: 'shield', title: tr.deniedTitle, text: tr.deniedText, button: tr.retry };
      case 'unavailable':
        return {
          icon: 'alert',
          title: tr.unavailableTitle,
          text: tr.unavailableText,
          detail: status.captureDetail,
        };
      default:
        break;
    }
    if (status.hasFrame) return null;
    const waited = performance.now() - this.liveSince;
    if (waited < FRAME_LATE_MS) return null;
    return {
      title: tr.waitingFrameTitle,
      text: waited > FRAME_VERY_LATE_MS ? tr.waitingFrameText : undefined,
      button: waited > FRAME_VERY_LATE_MS ? tr.reconnect : undefined,
    };
  }
}
