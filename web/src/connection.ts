import { probeHost, type TransportMode } from './api';
import type { RemoteStreamClient, SessionEndReason, StreamState } from './rtc';

/** Why there is no picture at the moment. */
export type LostReason = 'lost' | 'unreachable' | 'offline';

export type LinkPhase =
  | { kind: 'connecting' }
  | { kind: 'live' }
  /** Still connected, but the PC has been silent for a few seconds. */
  | { kind: 'unstable' }
  | { kind: 'waiting'; reason: LostReason; retryAt: number }
  | { kind: 'retrying'; reason: LostReason }
  /** Ended on purpose. Only the user starts it again. */
  | { kind: 'ended'; reason: SessionEndReason };

export interface LinkCallbacks {
  onPhase: (phase: LinkPhase) => void;
  /** The PC does not accept the saved login any more. */
  onLoginRejected: (revoked: boolean) => void;
  /** WebRTC did not work although the PC answers; the automatic connection is used from now on. */
  onTransportFallback: () => void;
}

const TICK_MS = 1000;
/** The host sends a ping every 2 seconds, so a longer silence means trouble. */
const UNSTABLE_MS = 4000;
const DEAD_MS = 8000;
/** After a pause of the page (sleep, app switch) the PC gets this long to answer. */
const VERIFY_MS = 2500;
/** A connection that lived this long was fine; the waiting times start again from the shortest. */
const STABLE_MS = 5000;
const RETRY_DELAYS_MS = [300, 1000, 2000, 4000, 8000, 15000];

function retryDelay(attempt: number): number {
  const base = RETRY_DELAYS_MS[Math.min(attempt, RETRY_DELAYS_MS.length - 1)];
  // Spread out, so that several devices do not return at the same moment.
  return Math.round(base * (0.85 + Math.random() * 0.3));
}

/**
 * Keeps the remote screen connected: notices dead links, tries again with growing pauses, and finds
 * out why it does not work. The stream client itself only knows a single connection.
 */
export class LinkSupervisor {
  private phase: LinkPhase = { kind: 'connecting' };
  private attempt = 0;
  /** Tells apart an attempt from the one that replaced it. */
  private openCount = 0;
  private openedAt = 0;
  private everLive = false;
  private disposed = false;
  private connectTimer: number | null = null;
  private retryTimer: number | null = null;
  private readonly tickTimer: number;
  private lastTickMs = performance.now();
  /** The PC must be heard after `since`, or the link counts as dead at `until`. */
  private verify: { since: number; until: number } | null = null;

  constructor(
    private readonly client: RemoteStreamClient,
    private transport: TransportMode,
    private readonly on: LinkCallbacks,
  ) {
    this.tickTimer = window.setInterval(this.tick, TICK_MS);
    window.addEventListener('online', this.onWake);
    window.addEventListener('pageshow', this.onWake);
    window.addEventListener('pagehide', this.onPageHide);
    document.addEventListener('visibilitychange', this.onVisibility);
  }

  /** Connects now, whatever the state is. */
  reconnect(): void {
    this.attempt = 0;
    this.open();
  }

  setTransport(mode: TransportMode): void {
    this.transport = mode;
    this.reconnect();
  }

  dispose(): void {
    this.disposed = true;
    this.clearTimers();
    window.clearInterval(this.tickTimer);
    window.removeEventListener('online', this.onWake);
    window.removeEventListener('pageshow', this.onWake);
    window.removeEventListener('pagehide', this.onPageHide);
    document.removeEventListener('visibilitychange', this.onVisibility);
  }

  /** To be called with every state of the stream client. */
  onStreamState(state: StreamState): void {
    if (this.disposed) return;
    if (state === 'disconnected') {
      void this.onLinkLost();
    } else if (state !== 'connecting' && this.phase.kind !== 'live') {
      this.clearTimers();
      this.verify = null;
      this.everLive = true;
      this.openedAt = performance.now();
      this.setPhase({ kind: 'live' });
    }
  }

  /** The host said why it closes the session. */
  onSessionEnded(reason: SessionEndReason): void {
    if (this.disposed) return;
    this.openCount++;
    this.clearTimers();
    this.setPhase({ kind: 'ended', reason });
    this.client.disconnect();
    if (reason === 'revoked') void this.checkLogin();
  }

  private async checkLogin(): Promise<void> {
    const probe = await probeHost();
    if (!this.disposed && probe.kind === 'unauthorized') this.on.onLoginRejected(true);
  }

  private setPhase(phase: LinkPhase): void {
    this.phase = phase;
    this.on.onPhase(phase);
  }

  private clearTimers(): void {
    if (this.connectTimer !== null) window.clearTimeout(this.connectTimer);
    if (this.retryTimer !== null) window.clearTimeout(this.retryTimer);
    this.connectTimer = null;
    this.retryTimer = null;
  }

  private lostReason(): LostReason {
    if (!navigator.onLine) return 'offline';
    return this.phase.kind === 'waiting' || this.phase.kind === 'retrying'
      ? this.phase.reason
      : 'lost';
  }

  private open(): void {
    this.openCount++;
    this.clearTimers();
    this.verify = null;
    this.setPhase(
      this.everLive || this.attempt > 0
        ? { kind: 'retrying', reason: this.lostReason() }
        : { kind: 'connecting' },
    );
    const patience = this.transport === 'web-rtc' ? 10000 : Math.min(12000, 6000 + this.attempt * 2000);
    this.connectTimer = window.setTimeout(() => {
      this.client.closeLink();
      void this.onLinkLost();
    }, patience);
    void this.client.connect(this.transport);
  }

  /** The connection broke, or could not be made. */
  private async onLinkLost(): Promise<void> {
    this.clearTimers();
    if (this.phase.kind === 'ended') return;
    const wasLive = this.phase.kind === 'live' || this.phase.kind === 'unstable';
    if (wasLive) {
      if (performance.now() - this.openedAt > STABLE_MS) this.attempt = 0;
      this.scheduleRetry(navigator.onLine ? 'lost' : 'offline');
      return;
    }
    const attempt = this.openCount;
    const probe = await probeHost();
    if (this.disposed || attempt !== this.openCount) return;
    switch (probe.kind) {
      case 'unauthorized':
        this.on.onLoginRejected(false);
        return;
      case 'remote_disabled':
        this.setPhase({ kind: 'ended', reason: 'remote_disabled' });
        return;
      case 'unreachable':
        this.scheduleRetry(navigator.onLine ? 'unreachable' : 'offline');
        return;
      case 'ok':
        if (this.transport === 'web-rtc') {
          this.transport = 'auto';
          this.on.onTransportFallback();
          this.open();
          return;
        }
        this.scheduleRetry('lost');
        return;
    }
  }

  private scheduleRetry(reason: LostReason): void {
    const delay = retryDelay(this.attempt);
    this.attempt++;
    this.setPhase({ kind: 'waiting', reason, retryAt: performance.now() + delay });
    this.retryTimer = window.setTimeout(() => this.open(), delay);
  }

  private readonly onWake = (): void => {
    if (this.phase.kind === 'waiting') {
      this.reconnect();
    } else if (this.phase.kind === 'live' || this.phase.kind === 'unstable') {
      this.askForLife();
    }
  };

  /**
   * The browser may keep the page, together with its open connection, for the back button. The PC
   * would go on sending the screen and list this device. `pageshow` connects again.
   */
  private readonly onPageHide = (): void => {
    if (this.phase.kind === 'ended') return;
    this.openCount++;
    this.clearTimers();
    this.client.disconnect();
    this.setPhase({ kind: 'waiting', reason: 'lost', retryAt: performance.now() });
  };

  private readonly onVisibility = (): void => {
    if (document.visibilityState === 'visible') this.onWake();
  };

  private askForLife(): void {
    if (this.verify) return;
    const now = performance.now();
    this.verify = { since: now, until: now + VERIFY_MS };
    this.client.ping();
  }

  private readonly tick = (): void => {
    const now = performance.now();
    const suspended = now - this.lastTickMs > TICK_MS * 3;
    this.lastTickMs = now;
    if (this.phase.kind !== 'live' && this.phase.kind !== 'unstable') return;
    if (document.visibilityState === 'hidden') return;
    // Timers stood still, so nothing could be received either: ask before judging.
    if (suspended) this.askForLife();

    const heard = this.client.lastHeardMs;
    if (this.verify) {
      if (heard > this.verify.since) this.verify = null;
      else if (now < this.verify.until) return;
    }
    const silence = now - heard;
    if (this.verify || silence > DEAD_MS) {
      this.verify = null;
      this.attempt = 0;
      this.open();
    } else if (silence > UNSTABLE_MS) {
      if (this.phase.kind === 'live') {
        this.setPhase({ kind: 'unstable' });
        this.client.ping();
      }
    } else if (this.phase.kind === 'unstable') {
      this.setPhase({ kind: 'live' });
    }
  };
}
