import {
  ApiError,
  escapeHtml,
  getSavedDeviceName,
  pairWithCode,
  PairResponse,
  pollApproval,
  setSavedDeviceName,
  setSavedToken,
} from './api';
import { fill, Lang, t, Translations } from './i18n';
import { icon } from './icons';
import { isDarkTheme, toggleTheme } from './theme';

/** A message above the form. */
interface Notice {
  /** A function, so that the text follows a change of the language. */
  text: (tr: Translations) => string;
  /** The code that was typed is wrong. */
  badCode?: boolean;
}

type Screen =
  | { kind: 'form' }
  /** The code was right; a person at the PC has to approve. */
  | { kind: 'waiting'; requestId: string }
  /** Logging in with the saved login. */
  | { kind: 'connecting' }
  | { kind: 'offline'; retryAt: number };

export interface GateCallbacks {
  onLang: (lang: Lang) => void;
  /** The login was saved. */
  onPaired: () => void;
  /** "Try now" on the screen for a PC that does not answer. */
  onRetry: () => void;
}

const REQUEST_KEY = 'link_pair_request';
const TRIED_KEY = 'link_pair_tried';
/** The host forgets a request after 10 minutes. */
const REQUEST_LIFETIME_MS = 10 * 60 * 1000;
const POLL_MS = 1500;
const POLL_SLOW_MS = 3000;
const POLL_SLOW_AFTER_MS = 60 * 1000;
const CODE_LENGTH = 10;

function digitsOf(raw: string): string {
  return raw.replace(/\D/g, '').slice(0, CODE_LENGTH);
}

function formatCode(raw: string): string {
  const digits = digitsOf(raw);
  return digits.length > 5 ? `${digits.slice(0, 5)}-${digits.slice(5)}` : digits;
}

function readJson<T>(key: string): T | null {
  try {
    return JSON.parse(localStorage.getItem(key) ?? 'null') as T | null;
  } catch {
    return null;
  }
}

/** The request that this device made before the page was closed or reloaded. */
function pendingRequest(): string | null {
  const saved = readJson<{ id: string; at: number }>(REQUEST_KEY);
  return saved?.id && Date.now() - saved.at < REQUEST_LIFETIME_MS ? saved.id : null;
}

function wasTried(code: string): boolean {
  return (readJson<string[]>(TRIED_KEY) ?? []).includes(code);
}

function markTried(code: string): void {
  const tried = readJson<string[]>(TRIED_KEY) ?? [];
  localStorage.setItem(TRIED_KEY, JSON.stringify([...tried, code].slice(-5)));
}

function explain(err: unknown, scanned: boolean): Notice {
  const status = err instanceof ApiError ? err.status : -1;
  if (status === 401) {
    return scanned ? { text: (tr) => tr.errQrExpired } : { text: (tr) => tr.errCodeWrong, badCode: true };
  }
  if (status === 403) return { text: (tr) => tr.errDeclined };
  if (status === 404) return { text: (tr) => tr.errRequestExpired };
  if (status === 429) return { text: (tr) => tr.errTooMany };
  if (status === 0 || status >= 500) return { text: (tr) => tr.errUnreachable };
  const error = err instanceof Error ? err.message : String(err);
  return { text: (tr) => fill(tr.errGeneric, { error }) };
}

/** Everything that is shown while there is no PC: pairing, waiting for approval, PC not reachable. */
export class Gate {
  private screen: Screen = { kind: 'connecting' };
  private notice: Notice | null = null;
  private code = '';
  private name = getSavedDeviceName();
  private busy = false;
  private pollTimer: number | null = null;
  private countdownTimer: number | null = null;
  private pollStartedAt = 0;
  private closed = false;

  constructor(
    private readonly root: HTMLElement,
    private lang: Lang,
    private readonly on: GateCallbacks,
  ) {
    document.addEventListener('visibilitychange', this.onVisibility);
  }

  dispose(): void {
    this.closed = true;
    this.stopTimers();
    document.removeEventListener('visibilitychange', this.onVisibility);
  }

  /** Asks for a code, unless a request is still waiting or a scanned code can be used. */
  begin(scannedCode: string | null, notice?: Notice['text']): void {
    const code = scannedCode ? digitsOf(scannedCode) : '';
    if (code.length === CODE_LENGTH && !wasTried(code)) {
      this.code = code;
      this.show({ kind: 'connecting' }, null);
      void this.pair(true);
      return;
    }
    const requestId = pendingRequest();
    if (requestId) {
      this.wait(requestId);
      return;
    }
    const text = scannedCode ? (tr: Translations) => tr.errQrExpired : notice;
    this.show({ kind: 'form' }, text ? { text } : null);
  }

  showConnecting(): void {
    this.show({ kind: 'connecting' }, null);
  }

  showOffline(retryAt: number): void {
    this.show({ kind: 'offline', retryAt }, null);
    this.countdownTimer = window.setInterval(() => this.updateCountdown(), 500);
  }

  private get tr(): Translations {
    return t(this.lang);
  }

  private show(screen: Screen, notice: Notice | null): void {
    this.stopTimers();
    const sameScreen = screen.kind === this.screen.kind && this.root.querySelector('.auth-card');
    // Trying again must not make the list of things to check disappear for a moment.
    const keepsOffline = this.screen.kind === 'offline' && screen.kind === 'connecting';
    this.notice = notice;
    if (keepsOffline) {
      this.screen = { kind: 'offline', retryAt: 0 };
      this.updateCountdown();
      return;
    }
    this.screen = screen;
    if (sameScreen) this.update();
    else this.render();
  }

  private stopTimers(): void {
    if (this.pollTimer !== null) window.clearTimeout(this.pollTimer);
    if (this.countdownTimer !== null) window.clearInterval(this.countdownTimer);
    this.pollTimer = null;
    this.countdownTimer = null;
  }

  // --- Pairing --------------------------------------------------------------------------------

  private async pair(scanned: boolean): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    this.update();
    setSavedDeviceName(this.name);
    try {
      const res = await pairWithCode(this.code, this.name);
      if (scanned) markTried(this.code);
      this.busy = false;
      this.code = '';
      this.onAnswer(res);
    } catch (err) {
      this.busy = false;
      const status = err instanceof ApiError ? err.status : -1;
      if (scanned && status === 401) {
        markTried(this.code);
        this.code = '';
      }
      this.show({ kind: 'form' }, explain(err, scanned));
      this.codeInput()?.select();
    }
  }

  private onAnswer(res: PairResponse): void {
    if (this.closed) return;
    if (res.status === 'approved' && res.token) {
      localStorage.removeItem(REQUEST_KEY);
      setSavedToken(res.token);
      this.on.onPaired();
    } else if (res.request_id) {
      localStorage.setItem(REQUEST_KEY, JSON.stringify({ id: res.request_id, at: Date.now() }));
      this.wait(res.request_id);
    }
  }

  private wait(requestId: string): void {
    this.pollStartedAt = Date.now();
    this.show({ kind: 'waiting', requestId }, null);
    this.schedulePoll();
  }

  private schedulePoll(): void {
    const slow = Date.now() - this.pollStartedAt > POLL_SLOW_AFTER_MS;
    this.pollTimer = window.setTimeout(() => void this.poll(), slow ? POLL_SLOW_MS : POLL_MS);
  }

  private async poll(): Promise<void> {
    this.pollTimer = null;
    if (this.screen.kind !== 'waiting') return;
    const { requestId } = this.screen;
    let answer: PairResponse | null = null;
    try {
      answer = await pollApproval(requestId);
    } catch (err) {
      const status = err instanceof ApiError ? err.status : -1;
      if (status === 403 || status === 404) {
        localStorage.removeItem(REQUEST_KEY);
        if (this.isWaitingFor(requestId)) this.show({ kind: 'form' }, explain(err, false));
        return;
      }
      // The network is gone for a moment: the request on the PC stays, so keep asking.
    }
    if (!this.isWaitingFor(requestId)) return;
    if (answer?.status === 'approved') this.onAnswer(answer);
    else this.schedulePoll();
  }

  private isWaitingFor(requestId: string): boolean {
    return !this.closed && this.screen.kind === 'waiting' && this.screen.requestId === requestId;
  }

  private readonly onVisibility = (): void => {
    // Coming back from the PC, or from another app: ask right away.
    if (document.visibilityState !== 'visible' || this.pollTimer === null) return;
    window.clearTimeout(this.pollTimer);
    void this.poll();
  };

  // --- Page -----------------------------------------------------------------------------------

  private codeInput(): HTMLInputElement | null {
    return this.root.querySelector('#pair-code');
  }

  private render(): void {
    const tr = this.tr;
    const langs: Array<[Lang, string]> = [
      ['ko', '한국어'],
      ['en', 'English'],
      ['zh', '简体中文'],
    ];
    this.root.innerHTML = `
      <header class="topbar">
        <div class="brand">
          <img src="./icon.svg" alt="">
          <span>${escapeHtml(tr.appName)}</span>
        </div>
        <div class="topbar-actions">
          <button type="button" class="btn icon-btn ghost" id="gate-theme" title="${escapeHtml(tr.switchTheme)}" aria-label="${escapeHtml(tr.switchTheme)}"></button>
          <select id="gate-lang" class="gate-lang" aria-label="${escapeHtml(tr.language)}">
            ${langs.map(([id, label]) => `<option value="${id}" ${id === this.lang ? 'selected' : ''}>${label}</option>`).join('')}
          </select>
        </div>
      </header>
      <main class="auth-backdrop">
        <svg class="auth-bg-net" viewBox="0 0 1440 820" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
          <path class="net-ln" stroke="#f8b47e" d="M-60 220 C 320 150, 740 290, 1500 180"/>
          <path class="net-ln" stroke="#60a5fa" d="M-60 360 C 380 280, 780 430, 1500 320"/>
          <path class="net-ln" stroke="#cbd5e1" d="M-60 510 C 340 440, 820 570, 1500 470"/>
          <path class="net-ln" stroke="#2dd4bf" d="M-60 660 C 400 590, 840 710, 1500 610"/>
        </svg>
        <div class="auth-wrap">
          ${this.screen.kind === 'connecting' ? this.connectingHtml(tr) : this.cardHtml(tr)}
        </div>
      </main>
    `;
    this.bind();
    this.update();
  }

  private connectingHtml(tr: Translations): string {
    return `
      <div class="auth-hero auth-connecting" role="status">
        <div class="auth-logo-glow"><img src="./icon.svg" alt=""></div>
        <div class="waiting-pill"><span class="waiting-spinner"></span><span>${escapeHtml(tr.connecting)}</span></div>
      </div>
    `;
  }

  private cardHtml(tr: Translations): string {
    const title = {
      form: tr.pairTitle,
      waiting: tr.waitingTitle,
      offline: tr.offlineTitle,
      connecting: tr.connecting,
    }[this.screen.kind];
    return `
      <div class="auth-hero">
        <div class="auth-logo-glow"><img src="./icon.svg" alt=""></div>
        <h1 class="auth-title">${escapeHtml(title)}</h1>
        ${this.screen.kind === 'form' ? `<p class="auth-tagline-bar">${escapeHtml(tr.tagline)}</p>` : ''}
      </div>
      <div class="auth-card">
        <div class="auth-notice" id="gate-notice" role="alert"></div>
        ${
          this.screen.kind === 'offline'
            ? this.offlineHtml(tr)
            : this.screen.kind === 'waiting'
              ? this.waitingHtml(tr)
              : this.formHtml(tr)
        }
      </div>
      ${
        this.screen.kind === 'form'
          ? `<div class="auth-trust-strip">
              <span class="trust-pill">${icon('shield', 12)} ${escapeHtml(tr.trustApproved)}</span>
              <span class="trust-pill">${icon('globe', 12)} ${escapeHtml(tr.trustDirect)}</span>
              <span class="trust-pill">${icon('monitor', 12)} ${escapeHtml(tr.trustSmooth)}</span>
              <span class="trust-pill">${icon('sliders', 12)} ${escapeHtml(tr.trustFast)}</span>
            </div>`
          : ''
      }
    `;
  }

  private formHtml(tr: Translations): string {
    return `
      <p class="auth-text">${escapeHtml(tr.pairSubtitle)}</p>
      <form id="pair-form" novalidate>
        <div class="field">
          <label for="pair-code">${icon('key', 13)} ${escapeHtml(tr.pairingCode)}</label>
          <input type="text" class="otp-code-input" id="pair-code" inputmode="numeric" autocomplete="one-time-code" maxlength="11" placeholder="${escapeHtml(tr.pairingPlaceholder)}" value="${escapeHtml(formatCode(this.code))}" aria-describedby="gate-notice">
        </div>
        <div class="field">
          <label for="pair-name">${icon('monitor', 13)} ${escapeHtml(tr.deviceName)}</label>
          <input type="text" id="pair-name" value="${escapeHtml(this.name)}" placeholder="${escapeHtml(tr.deviceNamePlaceholder)}" maxlength="60" autocomplete="off" aria-describedby="pair-name-hint">
          <p class="field-hint" id="pair-name-hint">${escapeHtml(tr.deviceNameHint)}</p>
        </div>
        <button type="submit" class="btn cta" id="pair-submit"></button>
      </form>
    `;
  }

  private waitingHtml(tr: Translations): string {
    return `
      <div class="waiting-pill" role="status">
        <span class="waiting-spinner"></span>
        <span>${escapeHtml(fill(tr.waitingApproval, { name: this.name }))}</span>
      </div>
      <button type="button" class="btn auth-wide" id="pair-cancel">${escapeHtml(tr.cancel)}</button>
    `;
  }

  private offlineHtml(tr: Translations): string {
    return `
      <p class="auth-text">${escapeHtml(tr.offlineNote)}</p>
      <ul class="auth-checks">
        <li>${icon('power', 16)}<span>${escapeHtml(tr.offlineCheckPower)}</span></li>
        <li>${icon('monitor', 16)}<span>${escapeHtml(tr.offlineCheckApp)}</span></li>
        <li>${icon('wifi', 16)}<span>${escapeHtml(tr.offlineCheckNetwork)}</span></li>
      </ul>
      <p class="auth-countdown" id="gate-countdown"></p>
      <button type="button" class="btn cta" id="gate-retry">${icon('refresh', 16)} ${escapeHtml(tr.tryNow)}</button>
    `;
  }

  private bind(): void {
    const byId = <T extends HTMLElement>(id: string) => this.root.querySelector<T>(`#${id}`);
    byId('gate-theme')!.onclick = () => {
      toggleTheme();
      this.update();
    };
    const langSel = byId<HTMLSelectElement>('gate-lang')!;
    langSel.onchange = () => {
      this.lang = langSel.value as Lang;
      this.on.onLang(this.lang);
      this.render();
      byId('gate-lang')?.focus();
    };

    const codeInput = this.codeInput();
    codeInput?.addEventListener('input', () => {
      const caretAtEnd = codeInput.selectionStart === codeInput.value.length;
      const formatted = formatCode(codeInput.value);
      // Correcting a digit in the middle must not move the caret to the end.
      if (caretAtEnd && codeInput.value !== formatted) codeInput.value = formatted;
      this.code = digitsOf(codeInput.value);
    });
    const nameInput = byId<HTMLInputElement>('pair-name');
    nameInput?.addEventListener('input', () => {
      this.name = nameInput.value;
    });
    const form = byId<HTMLFormElement>('pair-form');
    if (form) {
      form.onsubmit = (e) => {
        e.preventDefault();
        this.name = this.name.trim() || getSavedDeviceName();
        if (this.code.length !== CODE_LENGTH) {
          this.notice = { text: (tr) => tr.errCodeFormat, badCode: true };
          this.update();
          codeInput?.focus();
          return;
        }
        void this.pair(false);
      };
    }
    const cancel = byId('pair-cancel');
    if (cancel) {
      cancel.onclick = () => {
        localStorage.removeItem(REQUEST_KEY);
        this.show({ kind: 'form' }, null);
      };
    }
    const retry = byId('gate-retry');
    if (retry) retry.onclick = () => this.on.onRetry();
  }

  /** Refreshes the parts that change while a screen stays. */
  private update(): void {
    const tr = this.tr;
    const theme = this.root.querySelector('#gate-theme');
    if (theme) theme.innerHTML = icon(isDarkTheme() ? 'sun' : 'moon', 17);
    const notice = this.root.querySelector('#gate-notice');
    const text = this.notice?.text(tr) ?? '';
    if (notice && notice.textContent !== text) {
      notice.innerHTML = text ? `${icon('alert', 16)}<span>${escapeHtml(text)}</span>` : '';
      // With a phone on its side the button is far below.
      if (text) requestAnimationFrame(() => notice.scrollIntoView({ block: 'nearest' }));
    }
    const codeInput = this.codeInput();
    if (codeInput) {
      codeInput.setAttribute('aria-invalid', String(this.notice?.badCode === true));
      if (digitsOf(codeInput.value) !== this.code) codeInput.value = formatCode(this.code);
    }
    const submit = this.root.querySelector<HTMLButtonElement>('#pair-submit');
    if (submit) {
      submit.disabled = this.busy;
      submit.innerHTML = this.busy
        ? `<span class="waiting-spinner"></span> ${escapeHtml(tr.connecting)}`
        : `${icon('shield', 16)} ${escapeHtml(tr.connectBtn)}`;
    }
    this.updateCountdown();
  }

  private updateCountdown(): void {
    const el = this.root.querySelector('#gate-countdown');
    if (!el || this.screen.kind !== 'offline') return;
    const seconds = Math.ceil((this.screen.retryAt - performance.now()) / 1000);
    el.textContent = seconds > 0 ? fill(this.tr.retryIn, { s: seconds }) : this.tr.connecting;
  }
}
