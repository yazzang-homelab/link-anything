import { detectClientOs, escapeHtml } from './api';
import type { Lang, Translations } from './i18n';
import { icon } from './icons';
import { InputController, keyForChar, type Modifier } from './input';
import { FIELD_START, TextMirror } from './textmirror';

export interface KeyboardHooks {
  onToggle: (open: boolean) => void;
  /** The soft keyboard covers part of the page; this much of it is visible. */
  onVisibleArea: (height: number, offsetTop: number) => void;
}

interface RowKey {
  label: string;
  title?: string;
  /** Sticky: held on the PC until the next key or click. */
  mod?: Modifier;
  code?: string;
  /** Keeps typing while it is held down. */
  repeat?: boolean;
  shortcut?: string;
  ime?: boolean;
}

const FINISH_TEXT_MS = 600;
const PREVIEW_MS = 1500;
const DOUBLE_TAP_MS = 400;
const REPEAT_DELAY_MS = 400;
const REPEAT_MS = 60;
/** The page gets at least this much smaller when a soft keyboard opens. */
const KEYBOARD_MIN_PX = 120;

/** Keys that change nothing in the field, so they are sent as keys. Their names are also their codes. */
const FIELD_KEYS = new Set([
  'Enter', 'Tab', 'Escape', 'Delete', 'Home', 'End', 'PageUp', 'PageDown',
  'ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown',
  'F1', 'F2', 'F3', 'F4', 'F5', 'F6', 'F7', 'F8', 'F9', 'F10', 'F11', 'F12',
]);

/** Korean letters and the letter that is printed on the same key. */
const JAMO = 'ㅂㅈㄷㄱㅅㅛㅕㅑㅐㅔㅁㄴㅇㄹㅎㅗㅓㅏㅣㅋㅌㅊㅍㅠㅜㅡㅃㅉㄸㄲㅆㅒㅖ';
const JAMO_KEYS = 'qwertyuiopasdfghjklzxcvbnmqwertop';

function rowKeys(tr: Translations, mac: boolean): RowKey[] {
  const main = mac ? 'Cmd' : 'Ctrl';
  const shortcuts = mac
    ? ['Cmd+C', 'Cmd+V', 'Cmd+X', 'Cmd+Z', 'Cmd+A', 'Cmd+Tab', 'Cmd+Space', 'Cmd+Q']
    : ['Ctrl+C', 'Ctrl+V', 'Ctrl+X', 'Ctrl+Z', 'Ctrl+A', 'Alt+Tab', 'Alt+F4', 'Win+D'];
  const mods: RowKey[] = [
    { label: 'Ctrl', mod: 'ctrl' },
    { label: mac ? 'Option' : 'Alt', mod: 'alt' },
    { label: 'Shift', mod: 'shift' },
    { label: mac ? 'Cmd' : 'Win', mod: 'meta' },
  ];
  return [
    { label: 'Esc', code: 'Escape' },
    { label: 'Tab', code: 'Tab' },
    ...(main === 'Cmd' ? [mods[3], mods[0], mods[1], mods[2]] : mods),
    { label: '←', title: 'Left', code: 'ArrowLeft', repeat: true },
    { label: '↑', title: 'Up', code: 'ArrowUp', repeat: true },
    { label: '↓', title: 'Down', code: 'ArrowDown', repeat: true },
    { label: '→', title: 'Right', code: 'ArrowRight', repeat: true },
    { label: tr.imeKey, title: tr.imeToggle, ime: true },
    ...shortcuts.map((combo) => ({ label: combo, shortcut: combo })),
    ...(mac ? [] : [{ label: tr.startMenu, code: 'MetaLeft' }]),
    { label: 'Del', code: 'Delete', repeat: true },
    { label: 'Home', code: 'Home' },
    { label: 'End', code: 'End' },
    { label: 'PgUp', code: 'PageUp', repeat: true },
    { label: 'PgDn', code: 'PageDown', repeat: true },
    ...Array.from({ length: 12 }, (_, i) => ({ label: `F${i + 1}`, code: `F${i + 1}` })),
  ];
}

/** Typing with the keyboard of this device: the hidden field, and the row of extra keys above it. */
export class SoftKeyboard {
  private readonly mirror: TextMirror;
  private composition: string | null = null;
  private finishTimer: number | null = null;
  private previewTimer: number | null = null;
  private lastEnterMs = -Infinity;
  private readonly mods = new Map<Modifier, { button: HTMLElement; locked: boolean; at: number }>();
  private opened = false;
  /** The visible area when the keyboard was opened. */
  private area = { width: 0, height: 0, shrunk: false };

  constructor(
    private readonly field: HTMLInputElement,
    private readonly row: HTMLElement,
    private readonly preview: HTMLElement,
    private readonly input: InputController,
    private readonly hooks: KeyboardHooks,
    opts: { lang: Lang; tr: Translations; mac: boolean },
  ) {
    const holdCompositions =
      opts.lang === 'zh' || navigator.languages.some((l) => /^(zh|ja)/i.test(l));
    this.mirror = new TextMirror(
      {
        type: (text) => input.typeText(text),
        backspace: (count) => {
          for (let i = 0; i < count; i++) input.tapKey('Backspace', 'Backspace');
        },
      },
      { holdCompositions, plainPunctuation: detectClientOs() === 'ios' && !holdCompositions },
    );
    this.renderRow(rowKeys(opts.tr, opts.mac), opts.tr);
    this.bindField();
    window.visualViewport?.addEventListener('resize', this.onViewport);
    window.visualViewport?.addEventListener('scroll', this.onViewport);
  }

  dispose(): void {
    window.visualViewport?.removeEventListener('resize', this.onViewport);
    window.visualViewport?.removeEventListener('scroll', this.onViewport);
    this.close();
    this.clearTimer('finishTimer');
    this.clearTimer('previewTimer');
  }

  get isOpen(): boolean {
    return this.opened;
  }

  /** Must run during a tap, otherwise phones do not show their keyboard. */
  open(): void {
    const view = window.visualViewport;
    this.area = { width: innerWidth, height: view?.height ?? innerHeight, shrunk: false };
    this.resetField();
    this.field.focus({ preventScroll: true });
  }

  close(): void {
    if (document.activeElement === this.field) this.field.blur();
    else this.onBlur();
  }

  toggle(): void {
    if (this.opened) this.close();
    else this.open();
  }

  /** The key press or click that a modifier was waiting for has happened. */
  releaseOnce(): void {
    for (const [mod, state] of this.mods) {
      if (this.input.isLatched(mod) && !state.locked) this.input.latch(mod, false);
    }
    this.showModifiers();
  }

  /** Shows which modifiers are held. */
  showModifiers(): void {
    for (const [mod, state] of this.mods) {
      const held = this.input.isLatched(mod);
      if (!held) state.locked = false;
      state.button.setAttribute('aria-pressed', String(held));
      state.button.classList.toggle('is-locked', state.locked);
    }
  }

  // --- Field ----------------------------------------------------------------------------------

  private bindField(): void {
    const field = this.field;
    field.addEventListener('focus', () => {
      this.opened = true;
      this.row.hidden = false;
      this.hooks.onToggle(true);
    });
    field.addEventListener('blur', this.onBlur);

    field.addEventListener('compositionstart', () => {
      this.composition = '';
    });
    field.addEventListener('compositionupdate', (e) => {
      this.composition = e.data;
    });
    field.addEventListener('compositionend', () => {
      this.composition = null;
      this.onFieldChange();
      this.finishText();
    });
    field.addEventListener('input', () => this.onFieldChange());

    field.addEventListener('beforeinput', (e) => {
      // Some keyboards announce Enter only this way.
      if (e.inputType !== 'insertLineBreak' && e.inputType !== 'insertParagraph') return;
      e.preventDefault();
      this.pressEnter();
    });
    field.addEventListener('paste', (e) => {
      const text = e.clipboardData?.getData('text/plain');
      if (!text) return;
      e.preventDefault();
      this.finishText();
      this.input.pasteText(text);
    });
    field.addEventListener('keydown', (e) => this.onFieldKey(e));
  }

  private readonly onBlur = (): void => {
    if (!this.opened) return;
    this.opened = false;
    this.finishText();
    for (const mod of this.mods.keys()) this.input.latch(mod, false);
    this.showModifiers();
    this.row.hidden = true;
    this.hidePreview();
    this.hooks.onToggle(false);
  };

  private onFieldKey(e: KeyboardEvent): void {
    if (e.isComposing || e.key === 'Process' || e.key === 'Unidentified') return;
    const mods = { ctrl: e.ctrlKey, alt: e.altKey, meta: e.metaKey, shift: e.shiftKey };
    if ((e.ctrlKey || e.altKey || e.metaKey) && keyForChar(e.key.toLowerCase())) {
      // AltGr types characters, and the browser handles Ctrl+V with the `paste` event.
      if (e.getModifierState('AltGraph') || (e.code === 'KeyV' && !e.altKey)) return;
      e.preventDefault();
      this.finishText();
      this.input.pressChord(e.code, e.key, mods);
      return;
    }
    if (!FIELD_KEYS.has(e.key)) return;
    e.preventDefault();
    if (e.key === 'Enter') {
      this.pressEnter(mods);
      return;
    }
    this.finishText();
    this.resetField();
    this.input.tapKey(e.key, e.key, mods);
  }

  private pressEnter(mods = {}): void {
    // The same Enter can arrive as a key and as a line break.
    const now = performance.now();
    if (now - this.lastEnterMs < 40) return;
    this.lastEnterMs = now;
    this.finishText();
    this.resetField();
    this.input.tapKey('Enter', 'Enter', mods);
  }

  private onFieldChange(): void {
    if (this.hasModifier()) {
      this.pressTyped();
      return;
    }
    this.clearTimer('finishTimer');
    this.mirror.update(this.field.value, this.composition);
    if (this.mirror.hasPending) {
      this.finishTimer = window.setTimeout(() => {
        // A word that is still being chosen stays here.
        if (!this.composition || !this.mirror.isHeldBack(this.composition)) this.mirror.flush();
      }, FINISH_TEXT_MS);
    } else if (this.composition === null && this.mirror.isWornOut) {
      this.resetField();
    }
    this.showPreview();
  }

  /** Types everything that was waiting for more letters. */
  private finishText(): void {
    this.clearTimer('finishTimer');
    this.mirror.flush();
  }

  private resetField(): void {
    this.composition = null;
    this.mirror.reset();
    this.field.value = FIELD_START;
    this.field.setSelectionRange(FIELD_START.length, FIELD_START.length);
    this.hidePreview();
  }

  private hasModifier(): boolean {
    for (const mod of this.mods.keys()) if (this.input.isLatched(mod)) return true;
    return false;
  }

  /** With Ctrl and the like, a letter is a key and not text. */
  private pressTyped(): void {
    const value = this.field.value;
    const typed = value.startsWith(FIELD_START)
      ? value.slice(FIELD_START.length + this.mirror.typed.length)
      : '';
    const deleted = value.length < FIELD_START.length + this.mirror.typed.length;
    this.resetField();
    if (deleted) this.input.tapKey('Backspace', 'Backspace');
    for (const ch of typed) {
      const jamo = JAMO.indexOf(ch);
      const letter = jamo >= 0 ? JAMO_KEYS[jamo] : ch;
      const key = keyForChar(letter);
      if (key) this.input.pressChord(key.code, letter, { shift: key.shift });
    }
  }

  // --- Preview --------------------------------------------------------------------------------

  /** What was typed last, because the PC may show it far away or too small to read. */
  private showPreview(): void {
    const text = this.mirror.typed.split(/\s/).pop() ?? '';
    if (!text) {
      this.hidePreview();
      return;
    }
    this.preview.textContent = text.slice(-32);
    this.preview.hidden = false;
    this.clearTimer('previewTimer');
    this.previewTimer = window.setTimeout(() => this.hidePreview(), PREVIEW_MS);
  }

  private hidePreview(): void {
    this.preview.hidden = true;
  }

  private clearTimer(name: 'finishTimer' | 'previewTimer'): void {
    const timer = this[name];
    if (timer !== null) window.clearTimeout(timer);
    this[name] = null;
  }

  // --- Extra keys -----------------------------------------------------------------------------

  private renderRow(keys: RowKey[], tr: Translations): void {
    this.row.innerHTML = `
      <div class="key-scroll" role="toolbar" aria-label="${escapeHtml(tr.keyRowLabel)}">
        ${keys
          .map(
            (k, i) =>
              `<button type="button" class="key" data-key="${i}" ${k.mod ? 'aria-pressed="false"' : ''} ${k.title ? `aria-label="${escapeHtml(k.title)}"` : ''}>${escapeHtml(k.label)}</button>`,
          )
          .join('')}
      </div>
      <button type="button" class="key key-hide" aria-label="${escapeHtml(tr.keyboardHide)}">${icon('keyboard-hide', 20)}</button>
    `;
    // Keeps the focus in the field, so that the keyboard stays open.
    this.row.addEventListener('mousedown', (e) => e.preventDefault());
    this.row.addEventListener('contextmenu', (e) => e.preventDefault());
    this.row.querySelector<HTMLElement>('.key-hide')!.onclick = () => this.close();

    this.row.querySelectorAll<HTMLElement>('[data-key]').forEach((button) => {
      const key = keys[Number(button.dataset.key)];
      if (key.mod) {
        const mod = key.mod;
        this.mods.set(mod, { button, locked: false, at: -Infinity });
        button.onclick = () => this.tapModifier(mod);
      } else if (key.repeat) {
        this.bindRepeat(button, () => this.pressRowKey(key));
      } else {
        button.onclick = () => this.pressRowKey(key);
      }
    });
  }

  private pressRowKey(key: RowKey): void {
    this.finishText();
    this.resetField();
    if (key.ime) this.input.toggleIme();
    else if (key.shortcut) this.input.sendShortcut(key.shortcut);
    else if (key.code) this.input.tapKey(key.code, key.code);
  }

  /** Once: for the next key. Twice quickly: until it is tapped again. */
  private tapModifier(mod: Modifier): void {
    const state = this.mods.get(mod)!;
    const now = performance.now();
    this.finishText();
    if (!this.input.isLatched(mod)) {
      this.input.latch(mod, true);
    } else if (!state.locked && now - state.at < DOUBLE_TAP_MS) {
      state.locked = true;
    } else {
      this.input.latch(mod, false);
    }
    state.at = now;
    this.showModifiers();
  }

  private bindRepeat(button: HTMLElement, press: () => void): void {
    let timer = 0;
    let repeated = false;
    const stop = () => window.clearTimeout(timer);
    button.addEventListener('pointerdown', () => {
      repeated = false;
      const again = () => {
        repeated = true;
        press();
        timer = window.setTimeout(again, REPEAT_MS);
      };
      stop();
      timer = window.setTimeout(again, REPEAT_DELAY_MS);
    });
    // `pointercancel`: the row is being scrolled.
    for (const type of ['pointerup', 'pointercancel', 'pointerleave']) {
      button.addEventListener(type, stop);
    }
    button.onclick = () => {
      if (!repeated) press();
    };
  }

  // --- Soft keyboard on the screen ------------------------------------------------------------

  private readonly onViewport = (): void => {
    const view = window.visualViewport;
    if (!this.opened || !view) return;
    if (innerWidth !== this.area.width) {
      const height = Math.max(view.height, innerHeight);
      this.area = {
        width: innerWidth,
        height,
        shrunk: view.height < height - KEYBOARD_MIN_PX,
      };
    }
    const grown = view.height - this.area.height;
    if (grown < -KEYBOARD_MIN_PX) {
      this.area.shrunk = true;
    } else if ((this.area.shrunk && grown > -KEYBOARD_MIN_PX / 2) || grown > KEYBOARD_MIN_PX) {
      // Closed with the Back button of the phone, which leaves the focus in the field.
      this.close();
      return;
    }
    this.hooks.onVisibleArea(view.height, view.offsetTop);
  };
}
